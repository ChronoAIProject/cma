//! Resumable preparation and exact reads for unsegmented completed answers.
use crate::{agent_log_segments, agent_log_storage::QUARANTINE_FIELD, CoreStore};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{
    store::{breaks_answer_turn, AgentLogFinalAnswer, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind, AgentTranscriptMessage, AgentTranscriptRole,
};
use mongodb::{
    bson::{self, doc, Document},
    options::{Hint, ReadConcern},
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};
use std::future::Future;

mod prepare;
pub mod rules;

use rules::{
    account_gate, answer_in_window, answer_scope_matches, current_format, current_row,
    endpoints_match, nonblank_message, point_lineage, point_query, preparation_dispatch,
    read_receipt_points, ready_bound, retained_proof_matches, signed_coordinate, witness_matches,
    AccountReadiness, AnswerEvent, AnswerScope, CurrentFormat, CurrentRow, Phase, PhaseFacts,
    ProofFacts, Witness, WitnessFacts,
};

pub const COLLECTION: &str = "agent_legacy_answer_proofs_v1";
type Result<T> = std::result::Result<T, SandboxStoreError>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    #[serde(rename = "_id")]
    id: String,
    owner: String,
    answer: Witness,
    phase: Phase<Witness>,
}

impl Witness {
    // formal: core — Serialize and digest the entire original log row, and preserve its proved signed coordinate. | legacy_answer::rules::signed_coordinate
    fn new(entry: &AgentLogEntry) -> Result<Self> {
        let bytes = serde_json::to_vec(entry).map_err(|_| corrupt())?;
        Ok(Self {
            seq: coordinate(entry.seq)?,
            digest: layer2_core::document_artifacts::digest(&bytes),
        })
    }

    // formal: no decision — Borrow the stored row coordinate and exact digest bytes.
    fn facts(&self) -> WitnessFacts<'_> {
        WitnessFacts {
            sequence: self.seq,
            digest: self.digest.as_bytes(),
        }
    }

    // formal: core — Reconstruct the original row witness and apply the proved exact witness comparison. | legacy_answer::rules::witness_matches
    fn verify(&self, entry: &AgentLogEntry) -> Result<()> {
        let actual = Self::new(entry)?;
        if !witness_matches(self.facts(), actual.facts()) {
            return Err(corrupt());
        }
        Ok(())
    }
}

impl Proof {
    // formal: core — Decode the original BSON proof and apply the proved retained custody and phase rules. | legacy_answer::rules::retained_proof_matches
    fn decode(row: Document, agent: &Agent, sequence: i64) -> Result<Self> {
        let proof: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        let head = coordinate(agent.conversation.last_seq)?;
        let phase = match &proof.phase {
            Phase::Prefix { before } => PhaseFacts::Prefix { before: *before },
            Phase::Suffix { start, after } => PhaseFacts::Suffix {
                start: start.facts(),
                after: *after,
            },
            Phase::Ready { start, end } => PhaseFacts::Ready {
                start: start.facts(),
                end: end.facts(),
            },
        };
        if !retained_proof_matches(
            ProofFacts {
                key: &proof.id,
                owner: &proof.owner,
                answer: proof.answer.facts(),
                phase,
            },
            &key(agent, sequence),
            agent.owner.as_str(),
            sequence,
            head,
        ) {
            return Err(corrupt());
        }
        Ok(proof)
    }
}

// formal: core — Feed the original Agent incarnation and signed sequence to the same colon-separated key encoder. | legacy_answer::rules::legacy_answer_key_parts
fn key(agent: &Agent, sequence: i64) -> String {
    key_from_incarnation(&agent_log_segments::incarnation(agent), sequence)
}

// formal: core — Encode the proved original incarnation and signed sequence with the historical Rust formatter. | legacy_answer::rules::legacy_answer_key_parts
pub fn key_from_incarnation(incarnation: &str, sequence: i64) -> String {
    let (incarnation, sequence) = rules::legacy_answer_key_parts(incarnation, sequence);
    format!("{incarnation}:{sequence}")
}

// formal: core — Encode the exact requested Agent primary key. | conversation_receipt_replay::rules::receipt_agent_query
fn current_agent_filter(id: &str) -> Document {
    let (field, id) = crate::conversation_receipt_replay::rules::receipt_agent_query(id);
    doc! { (field): id }
}

// formal: core — Preserve the signed coordinate or return the original InvalidPage error. | legacy_answer::rules::signed_coordinate
pub fn coordinate(value: u64) -> Result<i64> {
    signed_coordinate(value).ok_or(SandboxStoreError::InvalidPage)
}

// formal: no decision — Return the original fixed corrupt-evidence error.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("Legacy final-answer evidence disagrees with its source".into())
}

/// Application-supplied observation, canonical codecs and Account ownership gates.
pub trait LegacyAnswerPort: Sync {
    fn unavailable(&self, error: mongodb::error::Error) -> SandboxStoreError;
    fn read_agent(&self, row: &Document) -> Result<Agent>;
    fn read_entry(&self, row: &Document) -> Result<AgentLogEntry>;
    fn find_current(
        &self,
        agents: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send;
    fn erasing(
        &self,
        database: &Database,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<bool>> + Send;
    fn fence_subject(
        &self,
        database: &Database,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<bool>> + Send;
}

// formal: core — Render the proved erasure admission result and retain the driver error through the caller port. | legacy_answer::rules::account_gate
fn enforce_account_gate(
    port: &impl LegacyAnswerPort,
    observed: mongodb::error::Result<bool>,
) -> Result<()> {
    match account_gate(observed) {
        AccountReadiness::Proceed => Ok(()),
        AccountReadiness::Erasing => Err(SandboxStoreError::AccountDeletionInProgress),
        AccountReadiness::Unavailable(error) => Err(port.unavailable(error)),
    }
}

// formal: core — Apply the proved row and format decisions before the original canonical Agent terminal-status check. | legacy_answer::rules::current_row
async fn current(
    port: &impl LegacyAnswerPort,
    agents: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Agent> {
    let row = port
        .find_current(agents, current_agent_filter(id), session, snapshot)
        .await
        .map_err(|error| port.unavailable(error))?;
    let row = match current_row(row.map(|row| {
        let quarantined = row.contains_key(QUARANTINE_FIELD);
        (row, quarantined)
    })) {
        CurrentRow::Missing => return Err(SandboxStoreError::NotFound),
        CurrentRow::Quarantined => return Err(corrupt()),
        CurrentRow::CheckFormat(row) => row,
    };
    match current_format(agent_log_segments::read_format(&row)) {
        CurrentFormat::Decode => {}
        CurrentFormat::Advanced => return Err(SandboxStoreError::CaptureAdvanced),
        CurrentFormat::Invalid(error) => return Err(error),
    }
    let agent = port.read_agent(&row)?;
    if agent.status.is_terminal() {
        return Err(SandboxStoreError::NotFound);
    }
    Ok(agent)
}

// formal: core — Execute the proved exact point query at the caller's original snapshot or transaction concern. | legacy_answer::rules::point_query
async fn point(
    port: &impl LegacyAnswerPort,
    log: &Collection<Document>,
    agent: &Agent,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<AgentLogEntry> {
    let plan = point_query(agent.id.as_str(), seq, snapshot);
    let mut query = log
        .find_one(doc! {(plan.agent_field):plan.agent,(plan.sequence_field):plan.sequence})
        .hint(Hint::Name(plan.hint.into()));
    if plan.snapshot {
        query = query.read_concern(ReadConcern::snapshot());
    }
    let row = query
        .session(session)
        .await
        .map_err(|error| port.unavailable(error))?
        .ok_or(SandboxStoreError::SequenceConflict)?;
    entry(port, &row, agent, seq)
}

// formal: core — Decode the original row, enforce the proved point lineage and retain the UTC parsing refusal. | legacy_answer::rules::point_lineage
fn entry(
    port: &impl LegacyAnswerPort,
    row: &Document,
    agent: &Agent,
    seq: i64,
) -> Result<AgentLogEntry> {
    let entry = port.read_entry(row)?;
    if !point_lineage(
        agent.id.as_str(),
        seq,
        entry.agent_id.as_str(),
        coordinate(entry.seq)?,
    ) || layer2_core::seconds_from_rfc3339(&entry.appended_at).is_none()
    {
        return Err(corrupt());
    }
    Ok(entry)
}

/// Name what one stored event means for the scan around an answer.
// formal: blocked — Name each stored event for the scan and keep its declared turn. | layer2_core AgentLogKind | The proof cannot read the Layer 2 event; one test fixes the exact turns and this one names every stored event. | legacy_answer_event::every_stored_event_has_one_meaning
pub fn answer_event(kind: &AgentLogKind) -> AnswerEvent {
    match kind {
        AgentLogKind::TurnStarted { turn_sequence, .. } => AnswerEvent::TurnStarted(*turn_sequence),
        AgentLogKind::TurnCompleted { turn_sequence } => AnswerEvent::TurnCompleted(*turn_sequence),
        AgentLogKind::AgentMessage { .. } | AgentLogKind::OwnerMessage { .. } => {
            AnswerEvent::Message
        }
        kind if breaks_answer_turn(kind) => AnswerEvent::Boundary,
        _ => AnswerEvent::Other,
    }
}

/// Return the text of a finished assistant message.
// formal: core — Read the text of an assistant message and keep it only when it is not blank. | legacy_answer::rules::nonblank_message
pub fn answer_text(kind: &AgentLogKind) -> Option<&str> {
    nonblank_message(match kind {
        AgentLogKind::AgentMessage { content } => Some(content.as_str()),
        _ => None,
    })
}

// formal: core — Return the original assistant text or its exact absence result. | legacy_answer::rules::nonblank_message
fn answer_content(entry: &AgentLogEntry) -> Result<&str> {
    answer_text(&entry.kind).ok_or(SandboxStoreError::NotFound)
}

// formal: no decision — Project the captured incarnation and the Agent's original custody fields.
fn answer_scope<'a>(agent: &'a Agent, incarnation: &'a str) -> AnswerScope<'a> {
    AnswerScope {
        incarnation,
        owner: agent.owner.as_str(),
        worktree: agent.worktree_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        head: agent.conversation.last_seq,
    }
}

impl CoreStore {
    // formal: no decision — Construct the fixed legacy-answer majority collection from the current Agent database.
    fn legacy_answer_proofs(&self) -> Collection<Document> {
        let agents = self.agents();
        majority_collection(
            &agents.client().database(&agents.namespace().db),
            COLLECTION,
        )
    }

    /// Let this process read the proof rows after their migration, and only with exactly these rights.
    // formal: blocked — Ask for the rights only after the whole migration, and refuse every other set. | MongoDB driver and the service's check of its rights | Two refusals in this order. The check of the rights is cma_service_auth::mongodb_authority::verify_shared_schema. | legacy_answer::proof_rows_are_read_only_after_their_migration
    pub async fn require_proof_reads(
        &self,
        migrated: bool,
        granted: impl FnOnce(&Document, &str, &Document) -> bool,
    ) -> std::result::Result<(), &'static str> {
        if !migrated {
            return Err("legacy answer reads require their completed schema migration");
        }
        let database = self.database();
        let status = database
            .run_command(doc! {"connectionStatus": 1, "showPrivileges": true})
            .await
            .map_err(|_| "legacy answer proof read authority unavailable")?;
        let required = doc! {"privileges": [{
            "resource": {"db": database.name(), "collection": COLLECTION},
            "actions": ["find", "listIndexes", "remove"],
        }]};
        if !granted(&status, database.name(), &required) {
            return Err("legacy answer proof read authority insufficient");
        }
        Ok(())
    }

    // formal: core — Apply the proved answer scope, window, readback and canonical endpoint/text rules while retaining the original same-session reads. | legacy_answer::rules::answer_in_window
    pub async fn read_legacy_answer(
        &self,
        port: &impl LegacyAnswerPort,
        agents: &Collection<Document>,
        log: &Collection<Document>,
        expected: &Agent,
        seq: u64,
        session: &mut ClientSession,
    ) -> Result<Option<AgentLogFinalAnswer>> {
        if !answer_in_window(i128::from(seq), i128::from(expected.conversation.last_seq)) {
            return Ok(None);
        }
        let seq = coordinate(seq)?;
        let proofs = self.legacy_answer_proofs();
        let database = proofs.client().database(&proofs.namespace().db);
        let Some(row) = proofs
            .find_one(doc! {"_id":key(expected, seq)})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|error| port.unavailable(error))?
        else {
            return Ok(None);
        };
        let agent = current(port, agents, expected.id.as_str(), session, true).await?;
        let current_incarnation = agent_log_segments::incarnation(&agent);
        let expected_incarnation = agent_log_segments::incarnation(expected);
        if !answer_scope_matches(
            answer_scope(expected, &expected_incarnation),
            answer_scope(&agent, &current_incarnation),
        ) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        enforce_account_gate(port, port.erasing(&database, &agent, session).await)?;
        let proof = Proof::decode(row, &agent, seq)?;
        let (Some((start, end)), _) = preparation_dispatch(&proof.phase) else {
            return Ok(None);
        };
        if !ready_bound(end.seq, coordinate(expected.conversation.last_seq)?) {
            return Ok(None);
        }
        let current_agent = &agent;
        let (_, [start_entry, answer, terminal]) = read_receipt_points(
            &mut *session,
            start.seq,
            seq,
            end.seq,
            |session, sequence| async move {
                let observed = point(port, log, current_agent, sequence, session, true).await?;
                Ok::<_, SandboxStoreError>((session, observed))
            },
        )
        .await?;
        start.verify(&start_entry)?;
        proof.answer.verify(&answer)?;
        end.verify(&terminal)?;
        let turn_sequence = start_entry.seq;
        if !endpoints_match(
            turn_sequence,
            answer_event(&start_entry.kind),
            answer_event(&terminal.kind),
        ) {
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
}
