//! Take over an existing Agent for an admission, with its binding, its parents and its first command.
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_io::AdmissionReceipt as CommandReceipt,
        store::{AgentAdmission, AgentCreation, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentOrigin, Sandbox, Workspace,
    },
    trigger_domain::Launch,
};
use mongodb::{
    bson::{bson, doc, serialize_to_document, Document},
    ClientSession, Collection,
};

use super::{
    binding_id, classify_agent_insert,
    first_command::{self, AdmissionPath, EvidenceRows, ReservationWork},
    input_evidence,
    records::{AdmissionReceipt, ReusedReceipt},
    reuse_history::{History, ReusedAgent},
    ADMISSION_INPUT,
};
use crate::{
    agent_access_requests::worker_rules::{exactly_one_match, next_claim_revision},
    agent_admission_errors::ApplyError,
    agent_admission_parents::advance_workspace,
    agent_log_segments::{
        publication::Publication,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::PublicationStore,
    },
    agent_log_storage::{append_readback::CompleteLogReader, scan_telemetry::ScanCaller},
    agent_stop_evidence::rules::required_value,
    sandbox_storage::agent_records::LIVE_STATUSES,
    worktrees::read_worktree,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    advances_parents, binding_version, message_step, must_be_unused, needs_binding, reuse_mode,
    ReuseMode, ReuseOrigin,
};

/// Advance the Sandbox of a reused Agent, and tell whether that revives the Sandbox.
pub type AdvanceSandbox<S> = for<'a, 's> fn(
    &'a S,
    &'a AgentAdmission,
    &'a Sandbox,
    &'a Workspace,
    &'a mut TransactionScope<'s>,
) -> BoxFuture<'a, Result<bool, ApplyError>>;

/// Admit the first message of a Trigger as a command that its Agent names.
pub type AttachMessage<S> = for<'a> fn(
    &'a S,
    Option<&'a Launch>,
    &'a AgentAdmission,
    &'a mut Agent,
    Option<u64>,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), ApplyError>>;

/// What a reuse borrows from the application.
pub struct ReuseWork<'c, S> {
    pub core: &'c CoreStore,
    pub evidence: EvidenceRows<'c>,
    pub reservation: ReservationWork<'c, S>,
    pub advance_sandbox: AdvanceSandbox<S>,
    pub attach_message: AttachMessage<S>,
}

/// The request with the parents that its transaction has read.
#[derive(Clone, Copy)]
pub struct ReuseRequest<'a> {
    pub admission: &'a AgentAdmission,
    pub workspace: &'a Workspace,
    pub sandbox: &'a Sandbox,
    /// Whether the request itself asks for a reuse.
    pub requested: bool,
    pub launch: Option<&'a Launch>,
}

/// An Agent that this request may take over, with its proved log.
struct Selected {
    agent: Agent,
    history: History,
    has_input: bool,
}

#[doc(hidden)]
// formal: blocked — Name who requests an Agent, as far as a reuse asks for it. | Layer 2 Agent origin | A manual request and a lifecycle operation never look for an Agent on their own. | agent_reuse::every_origin_has_its_way_to_an_agent
pub fn reuse_origin(origin: &AgentOrigin) -> ReuseOrigin {
    match origin {
        AgentOrigin::Trigger { .. } => ReuseOrigin::Trigger,
        AgentOrigin::WorkspaceProfile { .. } => ReuseOrigin::Profile,
        AgentOrigin::Manual | AgentOrigin::Lifecycle { .. } => ReuseOrigin::Other,
    }
}

// formal: core — Take over an Agent for this request, or answer that none fits. | MongoDB driver, Layer 2 admission and the application's parent and message operations | Publish on the read log, then write the binding, the parents and the first command, and read a revived Agent again. Also decided by agent_admission::reuse::rules::needs_binding, agent_admission::reuse::rules::advances_parents. | agent_admission::reuse::rules::reuse_mode
pub async fn reuse<S>(
    work: ReuseWork<'_, S>,
    request: ReuseRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<AdmissionReceipt>, ApplyError>
where
    S: PublicationStore<Identity = TransactionIdentity> + CompleteLogReader<Caller = ScanCaller>,
{
    let ReuseRequest { admission, .. } = request;
    let Some(mode) = reuse_mode(request.requested, reuse_origin(&admission.origin)) else {
        return Ok(None);
    };
    let (core, rows) = (work.core, work.evidence);
    let Some(selected) = Box::pin(select(&work, request, mode, scope)).await? else {
        return Ok(None);
    };
    let current = selected.agent;
    let mut agent = current.clone();
    let queued = admission.initialize_reused_agent(&mut agent, selected.has_input)?;
    let path = AdmissionPath::classify(admission)?;
    let has_message = queued.is_some();
    if has_message {
        prepare_message(admission, &mut agent, path);
    }
    let logs = new_entries(admission, &agent, queued);
    let change = ReusedAgent {
        admission,
        current: &current,
        next: &agent,
        logs: &logs,
    };
    let store = work.reservation.store;
    let recorded = Box::pin(selected.history.publish(store, change, scope)).await?;
    if needs_binding(mode, recorded.is_some()) {
        let publication = recorded.as_ref().map(|recorded| &recorded.publication);
        rows.reuse_bindings
            .insert_one(binding_row(admission, &agent, publication)?)
            .session(scope.session())
            .await
            .map_err(classify_agent_insert)?;
    }
    let revived = advances_parents(mode) && advance(&work, request, scope).await?;
    if has_message {
        Box::pin(admit_message(work, request, &mut agent, path, scope)).await?;
    }
    if revived {
        // A revival can give the selected Agent of a Paused Sandbox a lease in this transaction.
        let id = agent.id.as_str();
        let row = one_row(rows.agents, id, scope.session()).await?;
        agent = S::Reads::read_agent(&row)?;
    }
    let id = agent.worktree_id.as_str();
    let worktree = one_row(&core.worktree_rows(), id, scope.session()).await?;
    let creation = AgentCreation {
        worktree: read_worktree(&worktree)?,
        agent,
        initial_log: selected.history.initial,
    };
    creation.validate_replay()?;
    Ok(Some(reuse_receipt(creation, recorded)))
}

// formal: core — Select the newest Agent that this request may take over, and prove its log. | MongoDB driver and Layer 2 admission | Hold the Workspace before the search and the Agent before its use is read, so that a cleanup waits for this transaction or ends it. An earlier binding, an owner message and an admitted command each count as use. Also decided by agent_access_requests::worker_rules::exactly_one_match. | agent_admission::reuse::rules::must_be_unused
async fn select<S>(
    work: &ReuseWork<'_, S>,
    request: ReuseRequest<'_>,
    mode: ReuseMode,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Selected>, ApplyError>
where
    S: PublicationStore<Identity = TransactionIdentity> + CompleteLogReader<Caller = ScanCaller>,
{
    let ReuseRequest {
        admission,
        workspace,
        ..
    } = request;
    let (store, rows) = (work.reservation.store, work.evidence);
    let open = work
        .core
        .workspace_rows()
        .update_one(
            doc! {
                "_id": workspace.id.as_str(),
                "revision": workspace.revision as i64,
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
            },
            doc! {"$inc": {"owned_workspace_admission_fence": 1_i64}},
        )
        .session(scope.session())
        .await
        .map_err(ApplyError::Driver)?;
    if !exactly_one_match(open.matched_count) {
        return Err(SandboxStoreError::WorkspaceNotReady.into());
    }
    let Some(row) = rows
        .agents
        .find_one(candidate_query(admission, workspace, mode))
        .sort(doc! {"record.created_at": -1, "_id": -1})
        .session(scope.session())
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    let agent = S::Reads::read_agent(&row)?;
    if !admission.can_reuse(&agent, workspace, request.requested) {
        return Ok(None);
    }
    hold_agent(rows.agents, &agent, scope.session()).await?;
    let unused = must_be_unused(mode);
    let of_agent = doc! {"agent_id": agent.id.as_str()};
    if unused && has_row(rows.reuse_bindings, of_agent.clone(), scope.session()).await? {
        return Ok(None);
    }
    admission.materialize(workspace)?;
    let history = Box::pin(History::read(store, &agent, &row, scope)).await?;
    let has_input = history.has_input || has_row(rows.commands, of_agent, scope.session()).await?;
    if unused && has_input {
        return Ok(None);
    }
    Ok(Some(Selected {
        agent,
        history,
        has_input,
    }))
}

#[doc(hidden)]
// formal: blocked — Select the Agents of this owner, Workspace and profile that a way of reuse may take. | BSON document builder | A prepared Agent comes from a Workspace profile and has no first message. The Agent in the place of a profile comes from a Trigger and may have ended. | agent_reuse::every_way_of_reuse_has_its_own_candidates
pub fn candidate_query(
    admission: &AgentAdmission,
    workspace: &Workspace,
    mode: ReuseMode,
) -> Document {
    let mut query = doc! {
        "owner": admission.owner.as_str(),
        "workspace_id": workspace.id.as_str(),
        "record.profile.id": admission.profile.id.as_str(),
        "record.profile.digest": &admission.profile.digest,
        "channel_reuse_cleanup_admission": {"$exists": false},
    };
    if !matches!(mode, ReuseMode::Filled) {
        query.insert("status", doc! {"$in": LIVE_STATUSES});
        query.insert("record.requested_stop_reason", doc! {"$exists": false});
    }
    match mode {
        ReuseMode::Requested => {}
        ReuseMode::Prepared => {
            query.insert("record.origin.type", "workspace_profile");
            query.insert("record.work.warm_conversation_id", doc! {"$exists": true});
            query.insert("record.conversation.first_message", doc! {"$exists": false});
        }
        ReuseMode::Filled => {
            query.insert("record.origin.type", "trigger");
            query.insert(
                "$or",
                bson!([
                    {"creation_key": {"$regex": "^trigger-profile:"}},
                    {"record.work.warm_conversation_id": {"$exists": true}},
                ]),
            );
        }
    }
    query
}

/// Selection always writes the actual candidate, also for a reuse that only binds a creation key.
/// A closure must serialize with this transaction before the binding can commit.
// formal: core — Hold the selected Agent at its read revision against a cleanup. | MongoDB driver | Raise its reuse fence, and refuse an Agent that has changed. | agent_access_requests::worker_rules::exactly_one_match
async fn hold_agent(
    agents: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let revision = cma_kit_mongo::signed(agent.revision, "Agent revision")
        .map_err(SandboxStoreError::Corrupt)?;
    let held = agents
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "revision": revision,
                "channel_reuse_cleanup_admission": {"$exists": false},
            },
            doc! {"$inc": {"agent_reuse_admission_fence": 1_i64}},
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if exactly_one_match(held.matched_count) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: core — Keep a new first message on the Agent only while its path binds it there. | Layer 2 Agent and first message | Take the desktop of the request before the message can leave the Agent. | agent_admission::reuse::rules::message_step
fn prepare_message(admission: &AgentAdmission, agent: &mut Agent, path: AdmissionPath) {
    if let (Some(input), Some(message)) = (
        &admission.first_message,
        &mut agent.conversation.first_message,
    ) {
        message.desktop = input.desktop;
    }
    let step = message_step(agent.status, path.attaches());
    if step.settles {
        agent.work.settle(admission.event_at.clone());
    }
    if !step.keeps {
        agent.conversation.first_message = None;
    }
}

// formal: no decision — Give the entry of a reuse the last position and the time of the request.
fn new_entries(
    admission: &AgentAdmission,
    agent: &Agent,
    queued: Option<AgentLogKind>,
) -> Vec<AgentLogEntry> {
    let entry = queued.map(|kind| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: admission.event_at.clone(),
        kind,
    });
    entry.into_iter().collect()
}

#[doc(hidden)]
// formal: core — Write the binding of a request to its Agent. | BSON and the Layer 2 fingerprint | Name the owner, key, fingerprint and first input of the request, and the publication when the log has one. | agent_admission::reuse::rules::binding_version
pub fn binding_row(
    admission: &AgentAdmission,
    agent: &Agent,
    publication: Option<&Publication>,
) -> Result<Document, SandboxStoreError> {
    let mut binding = doc! {
        "_id": binding_id(admission)?,
        "document_schema_version": binding_version(publication.is_some()),
        "owner": admission.owner.as_str(),
        "creation_key": &admission.creation_key,
        "fingerprint": admission.fingerprint()?,
        ADMISSION_INPUT: input_evidence(admission)?,
        "agent_id": agent.id.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
    };
    if let Some(publication) = publication {
        let publication = serialize_to_document(publication)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        binding.insert("log_publication", publication);
    }
    Ok(binding)
}

// formal: core — Advance the Workspace and then the Sandbox of a reused Agent. | MongoDB driver and the application's Sandbox operation | A used up revision is a conflict, and a reuse races with creations and pauses at the same rows. | agent_access_requests::worker_rules::next_claim_revision
async fn advance<S>(
    work: &ReuseWork<'_, S>,
    request: ReuseRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<bool, ApplyError> {
    let ReuseRequest {
        admission,
        workspace,
        sandbox,
        ..
    } = request;
    let mut next = workspace.clone();
    next.revision = next_claim_revision(workspace.revision).ok_or_else(conflict)?;
    advance_workspace(work.core, workspace, &next, scope.session()).await?;
    let advance_sandbox = work.advance_sandbox;
    advance_sandbox(work.reservation.store, admission, sandbox, workspace, scope).await
}

// formal: core — Admit the new first message as a command, and name it on the Agent and the binding of a startup. | MongoDB driver and the application's reservations | A bound message comes with its own receipt, and a message without one is a conflict. The binding may name only one first command. | agent_access_requests::worker_rules::exactly_one_match
async fn admit_message<S>(
    work: ReuseWork<'_, S>,
    request: ReuseRequest<'_>,
    agent: &mut Agent,
    path: AdmissionPath,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let ReuseRequest {
        admission,
        sandbox,
        launch,
        ..
    } = request;
    let rows = work.evidence;
    let startup = first_command::startup_lease(rows.agents, agent, scope.session()).await?;
    let fence = startup.map(|lease| lease.op_fence);
    let command = if path.attaches() {
        let store = work.reservation.store;
        let attach = work.attach_message;
        attach(store, launch, admission, agent, fence, scope.session()).await?;
        bound_receipt(agent).ok_or_else(conflict)?
    } else {
        first_command::reserve(work.reservation, admission, agent, sandbox, scope.session()).await?
    };
    let Some(fence) = fence else {
        return Ok(());
    };
    let input = input_evidence(admission)?;
    first_command::record(rows, agent, Some(&command), input, fence, scope.session()).await?;
    let bound = rows
        .reuse_bindings
        .update_one(
            doc! {
                "_id": binding_id(admission)?,
                "agent_id": agent.id.as_str(),
                "startup_first_command": {"$exists": false},
            },
            doc! {"$set": {"startup_first_command": command.envelope.command_id.as_str()}},
        )
        .session(scope.session())
        .await
        .map_err(ApplyError::Driver)?;
    if exactly_one_match(bound.matched_count) {
        Ok(())
    } else {
        Err(conflict())
    }
}

#[doc(hidden)]
// formal: blocked — Read the command that the first message of an Agent names. | Layer 2 first message | No choice here. A missing message and a message without a command both name none. | agent_reuse::only_a_bound_message_has_a_receipt
pub fn bound_receipt(agent: &Agent) -> Option<CommandReceipt> {
    let message = agent.conversation.first_message.as_ref()?;
    let binding = message.common_binding.as_ref()?;
    Some(binding.receipt().clone())
}

// formal: core — Read one row by its identity, or report that it is missing. | MongoDB driver | The row is returned unchanged. | agent_stop_evidence::rules::required_value
async fn one_row(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Document, ApplyError> {
    let row = rows
        .find_one(doc! {"_id": id})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    required_value(row, SandboxStoreError::NotFound.into())
}

// formal: no decision — Tell whether any row matches this filter.
async fn has_row(
    rows: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let row = rows
        .find_one(filter)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(row.is_some())
}

#[doc(hidden)]
// formal: blocked — Report a reuse with its publication, or as an existing Agent without one. | Layer 2 creation | The creation is kept unchanged in both receipts. | agent_reuse::a_publication_makes_a_reused_receipt
pub fn reuse_receipt<Publication>(
    creation: AgentCreation,
    recorded: Option<Publication>,
) -> AdmissionReceipt<Publication> {
    match recorded {
        Some(recorded) => AdmissionReceipt::Reused(Box::new(ReusedReceipt { creation, recorded })),
        None => AdmissionReceipt::Existing(Box::new(creation)),
    }
}

// formal: no decision — Name the conflict with another admission.
fn conflict() -> ApplyError {
    SandboxStoreError::Conflict.into()
}
