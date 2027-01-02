//! Resumable preparation and exact reads for unsegmented completed answers.
use super::{
    agent_log::read_entry, agent_log_integrity::QUARANTINE_FIELD, agent_log_segments,
    agents::read_agent, durability::majority_collection, sandbox_mongo::MongoSandboxStore,
};
use layer2_core::sandbox::{
    store::{breaks_answer_turn, AgentLogFinalAnswer, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentTranscriptMessage, AgentTranscriptRole,
};
use mongodb::{
    bson::{self, doc, Document},
    options::{Hint, ReadConcern},
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

mod prepare;
pub(super) use prepare::advance;

pub(super) const COLLECTION: &str = "agent_legacy_answer_proofs_v1";
type Result<T> = std::result::Result<T, SandboxStoreError>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    #[serde(rename = "_id")]
    id: String,
    owner: String,
    answer: Witness,
    phase: Phase,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Witness {
    seq: i64,
    digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Phase {
    Prefix { before: i64 },
    Suffix { start: Witness, after: i64 },
    Ready { start: Witness, end: Witness },
}

impl Witness {
    fn new(entry: &AgentLogEntry) -> Result<Self> {
        let bytes = serde_json::to_vec(entry).map_err(|_| corrupt())?;
        Ok(Self {
            seq: coordinate(entry.seq)?,
            digest: layer2_core::document_artifacts::digest(&bytes),
        })
    }

    fn valid(&self) -> bool {
        self.seq > 0
            && self.digest.len() == 64
            && self.digest.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn verify(&self, entry: &AgentLogEntry) -> Result<()> {
        let actual = Self::new(entry)?;
        if self.seq != actual.seq || self.digest != actual.digest {
            return Err(corrupt());
        }
        Ok(())
    }
}

impl Proof {
    fn decode(row: Document, agent: &Agent, sequence: i64) -> Result<Self> {
        let proof: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        let head = coordinate(agent.conversation.last_seq)?;
        let valid = match &proof.phase {
            Phase::Prefix { before } => (2..=sequence).contains(before),
            Phase::Suffix { start, after } => {
                start.valid() && start.seq < sequence && (sequence..=head).contains(after)
            }
            Phase::Ready { start, end } => {
                start.valid()
                    && start.seq < sequence
                    && end.valid()
                    && end.seq > sequence
                    && end.seq <= head
            }
        };
        if proof.id != key(agent, sequence)
            || proof.owner != agent.owner.as_str()
            || proof.answer.seq != sequence
            || !proof.answer.valid()
            || !valid
        {
            return Err(corrupt());
        }
        Ok(proof)
    }
}

fn key(agent: &Agent, sequence: i64) -> String {
    format!("{}:{sequence}", agent_log_segments::incarnation(agent))
}

fn coordinate(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| SandboxStoreError::InvalidPage)
}

fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Legacy final-answer evidence disagrees with its source".into())
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    super::mongo_request_unavailable(error)
}

async fn current(
    agents: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Agent> {
    let row =
        cma_core_store::session_point::find_in_session(agents, doc! {"_id":id}, session, snapshot)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::NotFound)?;
    if row.contains_key(QUARANTINE_FIELD) {
        return Err(corrupt());
    }
    if agent_log_segments::read_format(&row)?.is_some() {
        return Err(SandboxStoreError::CaptureAdvanced);
    }
    let agent = read_agent(&row)?;
    if agent.status == AgentStatus::Deleted {
        return Err(SandboxStoreError::NotFound);
    }
    Ok(agent)
}

async fn point(
    log: &Collection<Document>,
    agent: &Agent,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<AgentLogEntry> {
    let mut query = log
        .find_one(doc! {"agent_id":agent.id.as_str(),"seq":seq})
        .hint(Hint::Name("agent_log_sequence".into()));
    if snapshot {
        query = query.read_concern(ReadConcern::snapshot());
    }
    let row = query
        .session(session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::SequenceConflict)?;
    entry(&row, agent, seq)
}

fn entry(row: &Document, agent: &Agent, seq: i64) -> Result<AgentLogEntry> {
    let entry = read_entry(row)?;
    if coordinate(entry.seq)? != seq
        || entry.agent_id != agent.id
        || layer2_core::seconds_from_rfc3339(&entry.appended_at).is_none()
    {
        return Err(corrupt());
    }
    Ok(entry)
}

fn answer_content(entry: &AgentLogEntry) -> Result<&str> {
    match &entry.kind {
        AgentLogKind::AgentMessage { content } if !content.trim().is_empty() => Ok(content),
        _ => Err(SandboxStoreError::NotFound),
    }
}

fn proofs(database: &Database) -> Collection<Document> {
    majority_collection(database, COLLECTION)
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    expected: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<Option<AgentLogFinalAnswer>> {
    if seq < 2 || seq >= expected.conversation.last_seq {
        return Ok(None);
    }
    let seq = coordinate(seq)?;
    let database = store.client.database(&store.agents.namespace().db);
    let Some(row) = proofs(&database)
        .find_one(doc! {"_id":key(expected, seq)})
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?
    else {
        return Ok(None);
    };
    let agent = current(&store.agents, expected.id.as_str(), session, true).await?;
    if agent_log_segments::incarnation(&agent) != agent_log_segments::incarnation(expected)
        || agent.owner != expected.owner
        || agent.worktree_id != expected.worktree_id
        || agent.workspace_id != expected.workspace_id
        || agent.sandbox_id != expected.sandbox_id
        || agent.conversation.last_seq < expected.conversation.last_seq
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
    if super::account_deletions::erasing_in_session(&database, &agent.owner, session)
        .await
        .map_err(unavailable)?
    {
        return Err(SandboxStoreError::AccountDeletionInProgress);
    }
    let proof = Proof::decode(row, &agent, seq)?;
    let Phase::Ready { start, end } = &proof.phase else {
        return Ok(None);
    };
    if end.seq > coordinate(expected.conversation.last_seq)? {
        return Ok(None);
    }
    let log = &store.agent_log;
    let start_entry = point(log, &agent, start.seq, session, true).await?;
    let answer = point(log, &agent, seq, session, true).await?;
    let terminal = point(log, &agent, end.seq, session, true).await?;
    start.verify(&start_entry)?;
    proof.answer.verify(&answer)?;
    end.verify(&terminal)?;
    let turn_sequence = start_entry.seq;
    if !matches!(start_entry.kind, AgentLogKind::TurnStarted { turn_sequence: declared, .. } if declared == turn_sequence)
        || terminal.kind != (AgentLogKind::TurnCompleted { turn_sequence })
    {
        return Err(corrupt());
    }
    Ok(Some(AgentLogFinalAnswer {
        turn_sequence,
        message: AgentTranscriptMessage {
            sequence: answer.seq,
            role: AgentTranscriptRole::Agent,
            content: answer_content(&answer).map_err(|_| corrupt())?.to_owned(),
            appended_at: answer.appended_at,
        },
    }))
}

impl MongoSandboxStore {
    pub(crate) async fn configure_legacy_answer_proofs(
        mut self,
        enabled: bool,
    ) -> std::result::Result<Self, &'static str> {
        if enabled {
            let database = self.client.database(&self.agents.namespace().db);
            if !super::migrations::legacy_answer_proofs::inspect(&database)
                .await?
                .is_empty()
            {
                return Err("legacy answer reads require their completed schema migration");
            }
            let status = database
                .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
                .await
                .map_err(|_| "legacy answer proof read authority unavailable")?;
            let required = doc! {"privileges":[{"resource":{"db":database.name(),"collection":COLLECTION},
            "actions":["find","listIndexes","remove"]}]};
            cma_service_auth::mongodb_authority::verify_shared_schema(
                &status,
                database.name(),
                &required,
            )
            .map_err(|_| "legacy answer proof read authority insufficient")?;
        }
        self.legacy_answer_proofs = enabled;
        Ok(self)
    }
}
