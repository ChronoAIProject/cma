//! Load the result of an earlier admission, and recognize what an unknown commit wrote.
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::AdmissionReceipt as CommandReceipt,
    store::{AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError},
    Agent, AgentCreationProvenance, AgentLogEntry, Sandbox, SandboxEvent, Workspace,
};
use mongodb::{
    action::FindOne,
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::{binding_id, require_replay_input};
use crate::{
    agent_admission_errors::helper_error::HelperError,
    agent_admission_replay_source::{legacy_initial, ReplayRead, ReplaySourcePort},
    agent_log_segment_reads::range_with_snapshot,
    agent_log_segments::{
        log_store::AgentLogs, read_observation::ReadPort,
        startup_failure::claim::StartupCommandWitness, writer_commit::Recorded,
        TransactionLogError,
    },
    guarded::GuardedWriteError,
    worktrees::read_worktree,
    CoreStore,
};

mod reconcile;
pub mod rules;
mod unknown;
pub use reconcile::reconcile_created;
use rules::{
    binding_is_request, bound_agent, reads_snapshot, replay_answer, startup_proof, BindingRefusal,
    ReplayAnswer, ReplayFact, ReuseBinding, StartupProof,
};
pub use unknown::{existing_admission_reader, reused_admission_reader};

/// Everything that the admission of a new Agent wrote.
pub struct CreatedReceipt {
    pub creation: AgentCreation,
    pub startup_command: Option<CommandReceipt>,
    pub startup_hold: Option<String>,
    pub provenance: AgentCreationProvenance,
    pub workspace: Workspace,
    pub sandbox: Sandbox,
    pub revival_event: Option<SandboxEvent>,
    pub worktree_event: SandboxEvent,
    pub agent_event: SandboxEvent,
}

/// An Agent that an admission took over, with the publication that recorded it.
pub struct ReusedReceipt {
    pub creation: AgentCreation,
    pub recorded: Recorded,
}

/// What one admission transaction did.
pub enum AdmissionReceipt {
    Created(Box<CreatedReceipt>),
    Existing(Box<AgentCreation>),
    Reused(Box<ReusedReceipt>),
}

impl AdmissionReceipt {
    // formal: blocked — Report a new Agent as created and every other one as existing. | Layer 2 admission result | Each of the three receipts keeps its own creation and its category. | admission_records::every_receipt_reports_its_own_creation
    pub fn result(&self) -> AgentAdmissionResult {
        match self {
            Self::Reused(receipt) => AgentAdmissionResult::Existing(receipt.creation.clone()),
            Self::Created(receipt) => AgentAdmissionResult::Created(receipt.creation.clone()),
            Self::Existing(creation) => AgentAdmissionResult::Existing(creation.as_ref().clone()),
        }
    }
}

/// A replayed admission with the rows that bind it to a reused Agent.
#[derive(Clone, Copy)]
pub struct BoundReplay<'a> {
    pub admission: &'a AgentAdmission,
    pub agent: &'a Agent,
    pub agent_row: &'a Document,
    pub binding: &'a Document,
}

/// Prove the first command of a startup by the rows of the same session.
pub type ProveStartup<A> =
    for<'a> fn(
        &'a A,
        &'a Document,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>>;

/// Refuse a reused Agent whose log does not hold the bound publication. The last argument says
/// whether the read names the snapshot of its session.
pub type RequirePublication<A> = for<'a> fn(
    &'a A,
    BoundReplay<'a>,
    &'a mut ClientSession,
    bool,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// Refuse an Agent whose Trigger command does not match its first message. The last argument says
/// whether the read names the snapshot of its session.
pub type RequireCommandReceipt<A> = for<'a> fn(
    &'a A,
    &'a Agent,
    &'a mut ClientSession,
    bool,
) -> BoxFuture<'a, Result<(), SandboxStoreError>>;

/// Read who created this Agent in the snapshot of the session.
pub type ReadProvenance<A> =
    for<'a> fn(
        &'a A,
        &'a str,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<AgentCreationProvenance>, SandboxStoreError>>;

/// The evidence of a replay that the application still reads, each on the session of its caller.
pub struct ReplayEvidence<A> {
    pub core: fn(&A) -> &CoreStore,
    pub startup_witness: ProveStartup<A>,
    pub require_publication: RequirePublication<A>,
    pub require_command_receipt: RequireCommandReceipt<A>,
}

/// The evidence of a new Agent that the application still reads, besides that of a replay.
pub struct CreatedEvidence<A> {
    pub replay: ReplayEvidence<A>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub creation_provenance: ReadProvenance<A>,
}

// formal: blocked — Load an earlier admission inside the transaction of the new one. | MongoDB driver | Every read stays on the caller's session, without a snapshot read concern. | admission_records::a_replay_reads_in_the_mode_of_its_caller
pub async fn replay_in_transaction<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    evidence: &ReplayEvidence<A>,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Option<AdmissionReceipt>, HelperError> {
    Box::pin(load_replay(
        store,
        evidence,
        admission,
        session,
        ReplayRead::Transaction,
    ))
    .await
}

// formal: blocked — Load an earlier admission in the caller's snapshot. | MongoDB driver | Every read names the snapshot, and a driver error is unavailable. | admission_records::a_replay_reads_in_the_mode_of_its_caller
pub async fn replay_at_snapshot<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    evidence: &ReplayEvidence<A>,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Option<AgentAdmissionResult>, SandboxStoreError> {
    Box::pin(load_replay(
        store,
        evidence,
        admission,
        session,
        ReplayRead::Snapshot,
    ))
    .await
    .map(|receipt| receipt.map(|receipt| receipt.result()))
    .map_err(load_error)
}

// formal: blocked — Load the admission that won this key, at the time of the lost insert. | MongoDB driver | The snapshot session names the supplied time, and a driver error is unavailable. | admission_records::a_lost_insert_reads_the_winner_at_its_time
pub async fn replay_after_duplicate<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    evidence: &ReplayEvidence<A>,
    admission: &AgentAdmission,
    snapshot_time: Timestamp,
) -> Result<Option<AgentAdmissionResult>, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(unavailable)?;
    replay_at_snapshot(store, evidence, admission, &mut session).await
}

// formal: core — Load the Agent of this key with its Worktree and first log entry, and accept it only as the replay of the same request. | MongoDB driver and the Layer 2 creation | Read the binding, the Agent, its input, startup, publication, command, Worktree and first entry in this order on the caller's session, then hand over the facts. Also decided by agent_admission::records::rules::reads_snapshot. | agent_admission::records::rules::replay_answer
pub async fn load_replay<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    evidence: &ReplayEvidence<A>,
    admission: &AgentAdmission,
    session: &mut ClientSession,
    read: ReplayRead,
) -> Result<Option<AdmissionReceipt>, HelperError> {
    let key = binding_id(admission)?;
    let core = (evidence.core)(store.application);
    let bindings = core.reuse_binding_rows();
    let binding = read_one(&bindings, doc! { "_id": key }, read)
        .session(&mut *session)
        .await
        .map_err(HelperError::Driver)?;
    let query = match &binding {
        Some(binding) => bound_query(admission, binding)?,
        None => doc! {
            "owner": admission.owner.as_str(),
            "creation_key": &admission.creation_key,
        },
    };
    let Some(row) = read_one(store.agents, query, read)
        .session(&mut *session)
        .await
        .map_err(HelperError::Driver)?
    else {
        let bound = binding.is_some();
        return match replay_answer(ReplayFact::Absent { bound }) {
            ReplayAnswer::NoReplay => Ok(None),
            _ => Err(damaged("Agent reuse binding target is missing").into()),
        };
    };
    let agent = P::read_agent(&row)?;
    require_replay_input(admission, &agent, binding.as_ref().unwrap_or(&row))?;
    require_startup(
        store.application,
        evidence.startup_witness,
        &row,
        &agent,
        session,
    )
    .await?;
    let snapshot = reads_snapshot(read);
    if let Some(binding) = &binding {
        let replay = BoundReplay {
            admission,
            agent: &agent,
            agent_row: &row,
            binding,
        };
        (evidence.require_publication)(store.application, replay, session, snapshot).await?;
    }
    (evidence.require_command_receipt)(store.application, &agent, session, snapshot).await?;
    let worktrees = core.worktree_rows();
    let worktree = read_one(&worktrees, doc! { "_id": agent.worktree_id.as_str() }, read)
        .session(&mut *session)
        .await
        .map_err(HelperError::Driver)?;
    let first = initial_log(store, &agent, session, read).await?;
    let creation = assemble_creation(agent, worktree, first)?;
    let fact = if binding.is_some() {
        creation.validate_replay()?;
        ReplayFact::Bound {
            workspace: creation.agent.workspace_id.as_str(),
            requested: admission.workspace_id.as_str(),
            same_profile: creation.agent.profile == admission.profile,
        }
    } else {
        ReplayFact::Keyed {
            same_request: admission.matches(&creation)?,
        }
    };
    match replay_answer(fact) {
        ReplayAnswer::Existing => Ok(Some(AdmissionReceipt::Existing(Box::new(creation)))),
        ReplayAnswer::Damaged => Err(damaged("Agent reuse binding lineage disagrees").into()),
        _ => Err(SandboxStoreError::AgentCreationConflict.into()),
    }
}

// formal: core — Name the snapshot read concern only for a replay outside a transaction. | MongoDB driver | Hand over the read mode of the replay. | agent_admission::records::rules::reads_snapshot
fn read_one(
    collection: &Collection<Document>,
    filter: Document,
    read: ReplayRead,
) -> FindOne<'_, Document> {
    let find = collection.find_one(filter);
    if reads_snapshot(read) {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    }
}

#[doc(hidden)]
// formal: core — Name the bound Agent of a reuse, or refuse a binding of another shape or request. | BSON binding and the Layer 2 fingerprint | Read each field of the binding under its name and compute the fingerprint only for a valid binding. Also decided by agent_admission::records::rules::binding_is_request. | agent_admission::records::rules::bound_agent
pub fn bound_query(
    admission: &AgentAdmission,
    binding: &Document,
) -> Result<Document, SandboxStoreError> {
    let shape = ReuseBinding {
        version: binding.get_i64("document_schema_version").ok(),
        has_publication: binding.contains_key("log_publication"),
        owner: binding.get_str("owner").ok(),
        creation_key: binding.get_str("creation_key").ok(),
    };
    if !binding_is_request(
        shape,
        admission.owner.as_str(),
        admission.creation_key.as_str(),
    ) {
        return Err(damaged("Agent reuse binding is invalid"));
    }
    let requested = admission.fingerprint()?;
    let agent = bound_agent(
        binding.get_str("fingerprint").ok(),
        requested.as_str(),
        binding.get_str("agent_id").ok(),
    )
    .map_err(|refusal| match refusal {
        BindingRefusal::OtherRequest => SandboxStoreError::AgentCreationConflict,
        BindingRefusal::NoAgent => damaged("Agent reuse binding has no Agent"),
    })?;
    Ok(doc! { "_id": agent, "owner": admission.owner.as_str() })
}

// formal: core — Prove the first command of a startup, and refuse an unfinished start without one. | BSON Agent row | Read the command field and the kind of the held operation, and ask the application only for a recorded command. | agent_admission::records::rules::startup_proof
async fn require_startup<A: Sync>(
    store: &A,
    prove: ProveStartup<A>,
    row: &Document,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), HelperError> {
    let operation = row
        .get_document("op_lease")
        .ok()
        .and_then(|lease| lease.get_str("op_kind").ok());
    match startup_proof(row.contains_key("startup_command"), operation) {
        StartupProof::Witness => {
            prove(store, row, agent, session).await?;
            Ok(())
        }
        StartupProof::Refused => Err(SandboxStoreError::Conflict.into()),
        StartupProof::Unneeded => Ok(()),
    }
}

// formal: blocked — Take the first log entry from the segments, or from the ordinary log without them. | MongoDB driver | The range before entry one is asked first, and only an Agent without segments is scanned. Decided by agent_admission::records::rules::reads_snapshot and agent_admission_replay_source::rules::replay_source_plan. | admission_records::the_first_entry_comes_from_the_ordinary_log_without_segments
async fn initial_log<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
    read: ReplayRead,
) -> Result<Option<AgentLogEntry>, HelperError> {
    match range_with_snapshot(store, agent, session, 0, 1, reads_snapshot(read)).await? {
        Some(entries) => Ok(entries.into_iter().next()),
        None => Ok(legacy_initial(store.application, agent, session, read).await?),
    }
}

#[doc(hidden)]
// formal: blocked — Join an Agent with its stored Worktree and first entry. | BSON Worktree row and the Layer 2 creation | A missing Worktree is reported before a missing entry, each with its own text. | admission_records::a_creation_needs_its_worktree_and_its_first_entry
pub fn assemble_creation(
    agent: Agent,
    worktree: Option<Document>,
    initial_log: Option<AgentLogEntry>,
) -> Result<AgentCreation, SandboxStoreError> {
    let worktree = worktree
        .as_ref()
        .map(read_worktree)
        .transpose()?
        .ok_or_else(|| damaged("agent worktree is missing"))?;
    let initial_log = initial_log.ok_or_else(|| damaged("agent initial log is missing"))?;
    Ok(AgentCreation {
        agent,
        worktree,
        initial_log,
    })
}

// formal: no decision — Report the error of a replay outside a transaction.
fn load_error(error: HelperError) -> SandboxStoreError {
    error.into_store_error(unavailable)
}

// formal: blocked — Report a driver error with its own text. | MongoDB driver error | The text of the source stays readable, and the category is unavailable. | admission_records::a_replay_without_an_answer_is_unavailable
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Report damaged admission rows with a fixed text. | String conversion | The category and the text are the original ones. | admission_records::a_creation_needs_its_worktree_and_its_first_entry
fn damaged(detail: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(detail.into())
}
