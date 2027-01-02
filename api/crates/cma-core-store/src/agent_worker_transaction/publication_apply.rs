//! Apply one Agent work step in the transaction of its publication, and name what the step wrote.
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        store::{
            validate_agent_cleanup_capacity_log_with_retry, validate_agent_work_mutation,
            validate_prepared_agent_open_ready, AgentSkillResultGuard, AgentStartupReady,
            AgentWorkMutation, AgentWorkPublicationParents, PreparedAgentOpenContext,
            SandboxStoreError,
        },
        Agent, AgentLogEntry, Sandbox, SandboxEvent, Worktree,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    ClientSession,
};
use serde::de::DeserializeOwned;

use super::{
    aggregate_writes::advance_worktree,
    contention::{diagnose_authority, diagnose_phase, diagnose_validation},
    owner_stop::settle_interrupted,
    pending_adoption::{
        prepared::Prepared,
        selection::{select, AdoptionStore, Selection},
    },
    publication_history::{self, AttemptHistory, History, PublishedWork},
    publication_parents::{
        fence_prepared_open, fence_publication_parents, fence_workspace_binding,
        settle_startup_lease, FencedParents,
    },
    publication_receipt::PublicationReceipt,
    publication_step::binds_workspace,
    publication_write::{append_history, final_work, interrupts_turn, publish_log, PublishedAgent},
    restart_ready,
    retired_sandbox::{ends_without_receipt, fence_retired_sandbox, RetiredSandbox},
    retry_audit::RetryAudits,
    sign_in, skill_result,
    startup_ready::AppendEvent,
};
use crate::{
    agent_commands::ApplyError as CommandError,
    agent_control_lineage::snapshot::LineageReaders,
    agent_control_transaction::publication::SettleStopBudget,
    agent_log_segments::{
        read_format, read_observation::ReadPort, transaction_scope::TransactionScope,
        writer_commit::Recorded,
    },
    agent_stop_evidence::{rules::required_value, StopParts},
    connection_recovery_activity::completed_update,
    notice_publication::{AgentNoticeBefore, NoticePublication, NoticePublicationSink},
    sandbox_storage::event_append::EventAppendError,
    work_publication::{rules::FenceFailure, FenceError},
    worktrees::read_worktree,
    CoreStore,
};

pub mod error;
pub mod rules;
pub use error::PublicationError;
use rules::{
    adds_entry, adoption_offer, obligation_failure, obligation_step, prior_log, publication_check,
    rebuild_step, ObligationStep, PriorLog, ProvedLog, PublicationCheck, RebuildStep,
};

/// A prepared Open that the worker observed, with the proof of its runtime.
pub type PreparedPublication<'a> = (&'a PreparedAgentOpenContext, &'a AgentStartupReady);

/// Hold the Sandbox against a deletion that started before this publication.
pub type HoldObligation<S> =
    for<'a> fn(&'a S, &'a SandboxId, &'a mut ClientSession) -> BoxFuture<'a, Result<bool, Error>>;

/// Write the owner row of this publication's Agent. The application owns that row.
pub type FenceAuthority<S> = for<'a> fn(
    &'a S,
    PublishedAgent<'a>,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), FenceError>>;

/// Read the revision of the preparation that an observed Open consumed. None means that it is not eligible.
pub type PreparedRevision<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a PreparedAgentOpenContext,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<Option<u64>, SandboxStoreError>>;

/// Meter a Sandbox that replaced this revision.
pub type RecordSaved<S> = for<'a> fn(
    &'a S,
    (&'a Sandbox, u64),
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), EventAppendError>>;

/// Settle the first message of an interrupted turn by the published entries.
pub type SettleFirstMessage<S> = for<'a> fn(
    &'a S,
    (&'a Agent, &'a [AgentLogEntry]),
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), CommandError>>;

/// What the application adds to the publication of a work step.
pub struct PublicationSteps<S, R> {
    pub readers: LineageReaders,
    pub sandbox_fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// The rows of the prepared Sandboxes.
    pub prepared_rows: &'static str,
    pub hold_obligation: HoldObligation<S>,
    pub fence_authority: FenceAuthority<S>,
    pub prepared_revision: PreparedRevision<S>,
    pub settle_budget: SettleStopBudget<S>,
    pub stop_parts: StopParts<R>,
    pub record_saved: RecordSaved<S>,
    pub settle_first_message: SettleFirstMessage<S>,
    pub append_event: AppendEvent<S>,
}

/// The application's store with its steps and its switches.
pub struct PublishingStore<'a, S, P, R> {
    pub adoption: AdoptionStore<'a, S, P>,
    pub steps: &'a PublicationSteps<S, R>,
    pub single_marker: bool,
    pub bounded_retries: bool,
    pub missing_runtime_stop: bool,
    pub audits: &'a RetryAudits,
    /// Takes the notices of a publication into its transaction.
    pub notices: Option<&'a dyn NoticePublicationSink>,
}

/// One work step with the evidence that its worker brought along.
pub struct WorkStep<'a> {
    pub mutation: &'a AgentWorkMutation,
    pub prepared: Option<PreparedPublication<'a>>,
    pub repeated_marker: Option<&'a AgentLogEntry>,
    pub rebuild_parents: Option<&'a AgentWorkPublicationParents>,
    pub skill_result: Option<&'a AgentSkillResultGuard>,
    /// The log that an earlier attempt staged for this publication.
    pub adoption: Option<&'a Prepared>,
    /// An earlier attempt found nothing to adopt.
    pub adoption_not_selected: bool,
    pub observed_connection: Option<AgentWorkPublicationParents>,
}

/// An observed Open with the revision of its preparation in this transaction.
type ProvedOpen<'a> = (PreparedPublication<'a>, u64);

/// The Agent of a publication as its transaction read it.
type Observed<'a> = (PublishedAgent<'a>, &'a Worktree);

/// Apply one work step on the session of its transaction. The caller commits it, or ends it with the named reason.
// formal: blocked — Read and hold the parents, publish on the segments, hold the authority, then judge and write the rest in the original order. | MongoDB driver and the steps of the application | Each step decides in its own function. See publication_apply::a_publication_ends_at_its_first_refusal and publication_apply::a_step_needs_its_stored_agent_and_worktree for the stopped prefix. | publication_apply::a_work_step_writes_in_its_order
pub async fn apply_publication<S: Sync, P: ReadPort, R>(
    store: &PublishingStore<'_, S, P, R>,
    step: &WorkStep<'_>,
    attempt: &mut AttemptHistory,
    mut scope: TransactionScope<'_>,
) -> Result<PublicationReceipt, PublicationError>
where
    R: Clone + DeserializeOwned,
{
    let (row, current, tree) = read_step(&store.adoption, step, &mut scope).await?;
    hold_rebuilt(store.adoption.core, (&current, &tree), step, &mut scope).await?;
    let (core, read_sandbox) = (store.adoption.core, store.adoption.read_sandbox);
    let (mutation, guard) = (step.mutation, step.skill_result);
    skill_result::fence(core, &current, mutation, guard, read_sandbox, &mut scope).await?;
    let source = PublishedAgent {
        row: &row,
        current: &current,
        mutation,
    };
    let recorded = publish_segmented(&store.adoption, source, step, &mut scope).await?;
    let session = scope.release();
    hold_obligation(store, source, session).await?;
    fence_authority(store, source, session).await?;
    // Decide eligibility in the publication's own snapshot. The same consumed
    // preparation revision is fenced below; no independent preflight can turn
    // a different snapshot into an unnecessary ordinary startup fallback.
    let prepared = prepared_open(store, &current, step.prepared, session).await?;
    let history = prior_history(store, source, step, (&recorded, attempt), session).await?;
    let prior = position(&current, recorded.as_ref(), history.as_deref());
    validate_agent_cleanup_capacity_log_with_retry(
        &current,
        mutation,
        prior.last,
        step.repeated_marker,
    )
    .map_err(PublicationError::Domain)?;
    check_step(store, (source, &tree), prior.entries, prepared, session).await?;
    let written = write_step(store, source, step, (history.as_deref(), &prior), session).await?;
    let (agent, logs, sign_in_sandbox) = written;
    let event = finish_step(store, (source, &tree), step, &agent, session).await?;
    Ok(PublicationReceipt {
        segmented: recorded,
        worktree: mutation.worktree.as_ref().map(|next| next.worktree.clone()),
        agent,
        logs,
        event,
        // The retired StopAgents wake registration was removed from the assembly.
        // Keep the receipt field for the publication transaction's compatibility
        // path while no longer calling the deleted module.
        retirement_woken: false,
        sign_in_sandbox,
    })
}

// formal: core — Require the stored Agent and its stored Worktree. | MongoDB driver and the row readers | Read the Agent first, then the Worktree that its row names. | agent_stop_evidence::rules::required_value
async fn read_step<S, P>(
    store: &AdoptionStore<'_, S, P>,
    step: &WorkStep<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<(Document, Agent, Worktree), PublicationError> {
    let missing = || PublicationError::Domain(SandboxStoreError::NotFound);
    let id = doc! {"_id": step.mutation.agent.id.as_str()};
    let row = scope.find_one(&store.core.agents(), id).await;
    let row = required_value(row.map_err(PublicationError::Driver)?, missing())?;
    let current = (store.read_agent)(&row).map_err(PublicationError::Domain)?;
    let id = doc! {"_id": current.worktree_id.as_str()};
    let tree = scope.find_one(&store.core.worktree_rows(), id).await;
    let tree = required_value(tree.map_err(PublicationError::Driver)?, missing())?;
    let tree = read_worktree(&tree).map_err(PublicationError::Domain)?;
    Ok((row, current, tree))
}

/// Hold the parents that a rebuilt publication was made from.
// formal: core — Publish a rebuilt step only over its own Agent revision and the observed parents. | MongoDB driver | The revision is compared before the first write. | agent_worker_transaction::publication_apply::rules::rebuild_step
async fn hold_rebuilt(
    core: &CoreStore,
    (current, tree): (&Agent, &Worktree),
    step: &WorkStep<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), PublicationError> {
    let Some(parents) = step.rebuild_parents else {
        return Ok(());
    };
    let mutation = step.mutation;
    let (stored, expected) = (current.revision, mutation.expected_agent_revision);
    let mut next = rebuild_step(stored, expected, None);
    if matches!(next, RebuildStep::Hold) {
        let fence = fence_publication_parents(core, current, tree, mutation, parents, scope);
        let held = matches!(fence.await?, FencedParents::Held);
        next = rebuild_step(stored, expected, Some(held));
    }
    match next {
        RebuildStep::Publish => Ok(()),
        RebuildStep::Hold | RebuildStep::Stale => Err(PublicationError::StaleProposal),
    }
}

/// Publish on the segments of the Agent, or end the transaction to stage its log first.
// formal: core — Select an adoption only while no log is staged for this publication. | MongoDB driver and Layer 2 types | A selected source and a replayed one end the transaction under their own names. Also decided by agent_worker_transaction::publication_write::rules::published_log. | agent_worker_transaction::publication_apply::rules::adoption_offer
async fn publish_segmented<S: Sync, P: ReadPort>(
    store: &AdoptionStore<'_, S, P>,
    source: PublishedAgent<'_>,
    step: &WorkStep<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Recorded>, PublicationError> {
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let segmented = read_format(row).map_err(PublicationError::Domain)?;
    let segmented = segmented.is_some();
    let (staged, unselected) = (step.adoption.is_some(), step.adoption_not_selected);
    if let Some(observed) = adoption_offer(staged, unselected, step.observed_connection) {
        let selected = select(store, row, current, mutation, segmented, observed, scope);
        selection_end(selected.await?)?;
    }
    let staged = step.adoption.map(|prepared| (store, prepared));
    Ok(publish_log(store.log, staged, source, segmented, scope).await?)
}

#[doc(hidden)]
// formal: blocked — Report a selected source and a replayed publication under their own names. | Adoption source with an Agent witness | An ordinary publication goes on. | publication_apply::each_selection_keeps_its_name
pub fn selection_end(selection: Selection) -> Result<(), PublicationError> {
    match selection {
        Selection::Ordinary => Ok(()),
        Selection::Stage(source) => Err(PublicationError::StagePending(source)),
        Selection::Replayed => Err(PublicationError::PendingReplayed),
    }
}

/// Whether the next Agent owes a cleanup that the previous one does not.
// formal: core — Name a publication that adds a cleanup debt. | Layer 2 cleanup debts | Compare whole debts. | agent_worker_transaction::publication_apply::rules::adds_entry
pub fn adds_obligation(previous: &Agent, next: &Agent) -> bool {
    let debts = &previous.work.cleanup_debt;
    adds_entry(&next.work.cleanup_debt, |debt| debts.contains(debt))
}

/// Serialize a new cleanup debt with the deletion of its Sandbox.
// formal: core — Publish a new cleanup debt only while its Sandbox is held. | MongoDB driver and Layer 2 types | Another publication writes nothing here. Also decided by agent_worker_transaction::publication_apply::rules::adds_entry and agent_worker_transaction::publication_apply::rules::obligation_failure. | agent_worker_transaction::publication_apply::rules::obligation_step
async fn hold_obligation<S, P, R>(
    store: &PublishingStore<'_, S, P, R>,
    source: PublishedAgent<'_>,
    session: &mut ClientSession,
) -> Result<(), PublicationError> {
    let (steps, current) = (store.steps, source.current);
    let adds = adds_obligation(current, &source.mutation.agent);
    let mut next = obligation_step(adds, None);
    if matches!(next, ObligationStep::Hold) {
        let held =
            (steps.hold_obligation)(store.adoption.log.application, &current.sandbox_id, session)
                .await;
        let held = held.map_err(hold_failure)?;
        next = obligation_step(adds, Some(held));
    }
    match next {
        ObligationStep::Publish => Ok(()),
        ObligationStep::Hold | ObligationStep::Refuse => {
            Err(PublicationError::Domain(SandboxStoreError::Conflict))
        }
    }
}

#[doc(hidden)]
// formal: core — Report a hold without a known result as unavailable. | MongoDB driver error | Read the label of the same error. | agent_worker_transaction::publication_apply::rules::obligation_failure
pub fn hold_failure(error: Error) -> PublicationError {
    let unknown = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let text = |error: Error| SandboxStoreError::Unavailable(error.to_string());
    obligation_failure(unknown, error, text).into()
}

// formal: blocked — Write the owner row, and report a refused owner. | tracing subscriber and the owner row of the application | Every refusal keeps its category and payload. | publication_apply::a_publication_ends_at_its_first_refusal
async fn fence_authority<S, P, R>(
    store: &PublishingStore<'_, S, P, R>,
    source: PublishedAgent<'_>,
    session: &mut ClientSession,
) -> Result<(), PublicationError> {
    let mutation = source.mutation;
    let fenced =
        (store.steps.fence_authority)(store.adoption.log.application, source, session).await;
    fenced.map_err(|error| {
        if let FenceFailure::Domain(error) = &error {
            diagnose_authority(mutation, error);
        }
        reported(mutation, "manager_authority", error.into())
    })
}

// formal: blocked — Report the phase of a driver error, and keep every error. | tracing subscriber and MongoDB driver error | The error is returned unchanged. | publication_apply::a_publication_ends_at_its_first_refusal
fn reported(
    mutation: &AgentWorkMutation,
    phase: &'static str,
    error: PublicationError,
) -> PublicationError {
    if let PublicationError::Driver(driver) = &error {
        diagnose_phase(mutation, phase, driver);
    }
    error
}

// formal: core — Publish an observed Open only with its consumed preparation. | MongoDB driver | Another publication reads nothing. | agent_stop_evidence::rules::required_value
async fn prepared_open<'a, S, P, R>(
    store: &PublishingStore<'_, S, P, R>,
    current: &Agent,
    prepared: Option<PreparedPublication<'a>>,
    session: &mut ClientSession,
) -> Result<Option<ProvedOpen<'a>>, PublicationError> {
    let Some(prepared) = prepared else {
        return Ok(None);
    };
    let read = store.steps.prepared_revision;
    let revision = read(store.adoption.log.application, current, prepared.0, session).await;
    let revision = revision.map_err(PublicationError::Domain)?;
    let revision = required_value(revision, PublicationError::PreparedIneligible)?;
    Ok(Some((prepared, revision)))
}

/// Read the proved history of a log without segments. It may be the history of an aborted attempt.
// formal: blocked — Read the history of a publication that recorded nothing on segments. | MongoDB driver and borrowed BSON | Decided by agent_worker_transaction::publication_write::rules::published_log: only a log without segments is left to the caller. | publication_apply::a_work_step_writes_in_its_order
async fn prior_history<S: Sync, P: ReadPort, R>(
    store: &PublishingStore<'_, S, P, R>,
    source: PublishedAgent<'_>,
    step: &WorkStep<'_>,
    (recorded, attempt): (&Option<Recorded>, &mut AttemptHistory),
    session: &mut ClientSession,
) -> Result<Option<std::sync::Arc<History>>, PublicationError> {
    if recorded.is_some() {
        return Ok(None);
    }
    let work = PublishedWork {
        current: source.current,
        row: source.row,
        mutation: source.mutation,
        selection: publication_history::Selection {
            ordinary: step.prepared.is_none(),
            repeated_marker: step.repeated_marker,
            reconciles_connection: step.observed_connection.is_some(),
        },
        single_marker: store.single_marker,
        bounded_retries: store.bounded_retries,
        audits: store.audits,
    };
    let read = publication_history::read(store.adoption.log, work, attempt, session);
    Ok(Some(Box::pin(read).await?))
}

// formal: core — Name the size and the end of the log before this publication. | Recorded publication and proved history | Borrow the entries of either source. | agent_worker_transaction::publication_apply::rules::prior_log
fn position<'a>(
    current: &Agent,
    recorded: Option<&'a Recorded>,
    history: Option<&'a History>,
) -> PriorLog<&'a AgentLogEntry> {
    let recorded = recorded.map(|recorded| recorded.latest_before.as_ref());
    let proved = history.map(|history| ProvedLog {
        entries: history.summary.entry_count(),
        last: history.last.as_ref(),
        scanned: history.entries.last(),
    });
    prior_log(current.conversation.last_seq, recorded, proved)
}

/// Have Layer 2 judge the step, and hold the parents that its judgment read.
// formal: core — Judge an observed Open with its proof, a step without a runtime receipt with its Sandbox, and every other step by itself. | Layer 2 validation and MongoDB driver | A first binding of the Workspace is held before the judgment. Also decided by agent_worker_transaction::publication_step::rules::binds_base, agent_worker_transaction::retired_sandbox::rules::needs_sandbox. | agent_worker_transaction::publication_apply::rules::publication_check
async fn check_step<S, P, R>(
    store: &PublishingStore<'_, S, P, R>,
    (source, tree): Observed<'_>,
    entries: u64,
    prepared: Option<ProvedOpen<'_>>,
    session: &mut ClientSession,
) -> Result<(), PublicationError> {
    let PublishedAgent {
        current, mutation, ..
    } = source;
    let (core, read_sandbox) = (store.adoption.core, store.adoption.read_sandbox);
    if binds_workspace(current, tree, mutation) {
        fence_workspace_binding(core, current, mutation, read_sandbox, session).await?;
    }
    let refused = |error| {
        diagnose_validation(current, mutation, &error);
        PublicationError::Domain(error)
    };
    match publication_check(prepared, ends_without_receipt(current, mutation)) {
        PublicationCheck::Prepared(((observed, proof), revision)) => {
            validate_prepared_agent_open_ready(current, tree, entries, mutation, proof)
                .map_err(refused)?;
            let prepared = (store.steps.prepared_rows, revision);
            let parents = (current, tree);
            fence_prepared_open(core, parents, observed, prepared, read_sandbox, session).await?;
        }
        PublicationCheck::WithSandbox => {
            let sandboxes = RetiredSandbox {
                read: read_sandbox,
                missing_runtime_stop: store.missing_runtime_stop,
            };
            let work = (current, tree, entries);
            let fence = fence_retired_sandbox(core, sandboxes, work, mutation, session);
            // Keep the state of this rare step off the publication's poll frame.
            Box::pin(fence).await?;
        }
        PublicationCheck::Ordinary => {
            validate_agent_work_mutation(current, tree, entries, mutation).map_err(refused)?;
        }
    }
    Ok(())
}

/// The final Agent and its numbered entries, with the Sandbox of a sign-in request.
type Written = (Agent, Vec<AgentLogEntry>, Option<Sandbox>);

/// Write the Agent and everything that follows from its new log.
// formal: core — Settle the first message only for a publication that interrupts the turn. | MongoDB driver and the rows of the application | Close the budget of the turn, apply a sign-in request, write the Agent with a log outside of segments, stage its notice, settle an observed Open and keep the clock of a reconnection, in this order. | agent_worker_transaction::publication_write::rules::interrupted_turn
async fn write_step<S: Sync, P: ReadPort, R>(
    store: &PublishingStore<'_, S, P, R>,
    source: PublishedAgent<'_>,
    step: &WorkStep<'_>,
    (history, prior): (Option<&History>, &PriorLog<&AgentLogEntry>),
    session: &mut ClientSession,
) -> Result<Written, PublicationError>
where
    R: Clone + DeserializeOwned,
{
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let (steps, log, core) = (store.steps, store.adoption.log, store.adoption.core);
    let (budget, parents) = ((log.application, steps.settle_budget), step.rebuild_parents);
    let stored = (row, current);
    settle_interrupted(budget, stored, mutation, parents, steps.stop_parts, session).await?;
    let (read, fields) = (store.adoption.read_sandbox, steps.sandbox_fields);
    let signed_in = sign_in::apply(core, current, mutation, read, fields, session).await?;
    if let Some(write) = &signed_in {
        let saved = (&write.sandbox, write.previous_revision);
        (steps.record_saved)(log.application, saved, session).await?;
    }
    let (next, logs) = final_work(source)?;
    if let Some(history) = history {
        append_history((log, core), source, (&next, &logs), history, session).await?;
    }
    stage_notice(store.notices, current, (&next, &logs), session).await?;
    if step.prepared.is_some() {
        settle_startup_lease(core, current, session).await?;
    }
    if interrupts_turn(mutation) {
        let settled =
            (steps.settle_first_message)(log.application, (current, &logs), session).await;
        settled.map_err(error::first_message_failure)?;
    }
    let update = completed_update(row, current, &next, prior.head, &logs);
    if let Some(update) = update.map_err(PublicationError::Domain)? {
        core.write_recovery_activity(&next, update, session).await?;
    }
    Ok((next, logs, signed_in.map(|write| write.sandbox)))
}

/// Hand the change of the Agent and its new entries to the notices.
// formal: blocked — Stage the notice of this publication only where the application takes notices. | MongoDB driver and the notice port of the application | The Agent before the publication is the one that this transaction read. A driver error ends the publication. | publication_apply::a_publication_stages_its_notice_in_its_own_transaction
async fn stage_notice(
    notices: Option<&dyn NoticePublicationSink>,
    current: &Agent,
    (after, new_entries): (&Agent, &[AgentLogEntry]),
    session: &mut ClientSession,
) -> Result<(), PublicationError> {
    let Some(notices) = notices else {
        return Ok(());
    };
    let before = AgentNoticeBefore {
        id: current.id.clone(),
        owner: current.owner.clone(),
        status: current.status,
    };
    let publication = NoticePublication::AgentLogs {
        before,
        after,
        new_entries,
    };
    let staged = notices.stage(session, publication).await;
    staged.map_err(PublicationError::Driver)
}

/// End a Restart, write the Worktree and append the event of the step.
// formal: blocked — End the Restart, write the Worktree and append the event in this order, and bind the event to a staged log. | MongoDB driver and the event writer of the application | A step without a Worktree or without an event writes none. | publication_apply::a_work_step_writes_in_its_order
async fn finish_step<S, P, R>(
    store: &PublishingStore<'_, S, P, R>,
    (source, tree): Observed<'_>,
    step: &WorkStep<'_>,
    next: &Agent,
    session: &mut ClientSession,
) -> Result<Option<SandboxEvent>, PublicationError> {
    let (steps, core, mutation) = (store.steps, store.adoption.core, source.mutation);
    let (readers, parents) = ((core, steps.readers), step.rebuild_parents);
    let agents = (source.row, source.current, next);
    restart_ready::finish(readers, agents, parents, session).await?;
    if let Some(next) = &mutation.worktree {
        let advanced = advance_worktree(core, tree, &next.worktree, session).await;
        advanced.map_err(|error| reported(mutation, "worktree_write", error.into()))?;
    }
    let Some(kind) = &mutation.sandbox_event else {
        return Ok(None);
    };
    let place = (&next.sandbox_id, mutation.appended_at.as_str());
    let event =
        (steps.append_event)(store.adoption.log.application, place, kind.clone(), session).await?;
    if let Some(adoption) = step.adoption {
        adoption.bind_sandbox_event(core, &event, session).await?;
    }
    Ok(Some(event))
}
