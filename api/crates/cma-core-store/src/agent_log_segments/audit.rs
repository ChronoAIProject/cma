//! Fenced scrub: snapshot source, bounded staged writes, resumable promotion.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, doc, Binary, Document},
    Client, ClientSession, Database,
};
use serde::{Deserialize, Serialize};

use super::{
    active_proof::prepare_command::PrepareTransaction, corrupt, digest, read_observation::ReadPort,
    Head, AUDITS, EVIDENCE, HEADS, MAX_BYTES, MAX_ENTRIES,
};
use cma_kit_mongo::majority_collection;

pub mod collect;
mod output;
pub mod persistence;
pub mod progress;
#[doc(hidden)]
pub mod progress_rules;
mod rebuild;
#[doc(hidden)]
pub mod rules;
use progress_rules::{audit_status, AuditStatus};
pub use rebuild::install;
use rules::{
    commit_confirmed, record_fits, unit_report, unit_start, CheckedPrefix, StoredRecord,
    UnitReport, UnitResult, UnitStart,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    next_ordinal: i64,
    checked_entries: i64,
    checked_bytes: i64,
    #[serde(deserialize_with = "super::required_nullable")]
    previous_seal: Option<Binary>,
    semantic: AgentLogProjectionState,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum Stage {
    Collecting {
        generation: String,
    },
    Promoting {
        generation: String,
        completed: Box<Checkpoint>,
        tail: bool,
        #[serde(deserialize_with = "super::required_nullable")]
        cursor: Option<String>,
    },
}
impl Stage {
    // formal: blocked — Read the private generation that both phases store. | Serde tagged phases with Layer 2 state | Both phases keep it under the same name. | agent_log_audit_unit::both_phases_store_their_generation
    #[doc(hidden)]
    pub fn generation(&self) -> &str {
        match self {
            Self::Collecting { generation } | Self::Promoting { generation, .. } => generation,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    #[serde(rename = "_id")]
    id: String,
    format_version: i64,
    agent_id: String,
    incarnation: String,
    audit_id: String,
    holder: String,
    expires_at_ms: i64,
    fence: i64,
    step: i64,
    status: String,
    through_seq: i64,
    head_revision: i64,
    result_generation: String,
    captured_head: Head,
    captured_agent: Agent,
    completed: Checkpoint,
    #[serde(deserialize_with = "super::required_nullable")]
    pub stage: Option<Stage>,
}

impl Checkpoint {
    // formal: no decision — Name the three stored positions of this checkpoint.
    fn prefix(&self) -> CheckedPrefix {
        CheckedPrefix {
            next_ordinal: self.next_ordinal,
            entries: self.checked_entries,
            bytes: self.checked_bytes,
        }
    }
}

// formal: no decision — Open the named collection with the original majority settings.
fn collection(database: &Database, name: &str) -> mongodb::Collection<Document> {
    majority_collection(database, name)
}
// formal: no decision — Add the original audit context to a driver error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(format!("Agent log audit storage: {error}"))
}
// formal: no decision — Read the application clock.
fn now() -> i64 {
    bson::DateTime::now().timestamp_millis()
}
// formal: no decision — Join both identifiers with their byte lengths.
fn id(agent: &str, audit: &str) -> String {
    format!("{}:{agent}{}:{audit}", agent.len(), audit.len())
}

// formal: core — Report success only for an acknowledged commit. | MongoDB transaction | Commit once on the caller's session and otherwise ask for a resume under the same audit ID. | agent_log_segments::audit::rules::commit_confirmed
async fn commit(
    transaction: &impl PrepareTransaction,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    if commit_confirmed(transaction.commit(session).await) {
        Ok(())
    } else {
        Err(SandboxStoreError::Unavailable(
            "Agent log audit commit unresolved; resume the same audit ID".into(),
        ))
    }
}

/// No runtime lease, source writes or live generation changes. Each invocation
/// validates at most one physical unit; resumed promotion never rescans source.
// formal: core — Claim, collect and promote one unit, and record damaged source as a corrupt audit. | MongoDB driver | Skip collection for a validated unit, then report progress, persist the corrupt status or return the failure. | agent_log_segments::audit::rules::unit_report
pub async fn run_unit<P: ReadPort>(
    client: &Client,
    database: &Database,
    agent: &str,
    audit: &str,
    cancel: bool,
    transaction: &impl PrepareTransaction,
) -> Result<String, SandboxStoreError> {
    let mut progress =
        progress::claim::<P>(client, database, agent, audit, cancel, transaction).await?;
    let start = unit_start(
        progress.running(),
        matches!(progress.stage, Some(Stage::Promoting { .. })),
    );
    let collected = match start {
        UnitStart::Settled => return Ok(progress.status),
        UnitStart::Collect => collect::run::<P>(client, database, &mut progress, transaction).await,
        UnitStart::Promote => Ok(()),
    };
    let result = match collected {
        Ok(()) => persistence::promote(client, database, &mut progress, transaction).await,
        Err(error) => Err(error),
    };
    match unit_report(unit_result(&result)) {
        UnitReport::Progress | UnitReport::Failure => result?,
        UnitReport::Quarantine => {
            progress.status = "corrupt".into();
            progress.stage = None;
            persistence::write(
                client,
                database,
                &mut progress,
                &persistence::Batch::default(),
                transaction,
            )
            .await?;
            return Ok(progress.status);
        }
    }
    P::evidence_lag(
        "audit",
        progress.completed.checked_entries,
        progress.through_seq,
    );
    Ok(progress.status)
}

impl Progress {
    // formal: core — Name the audit that may still advance. | Rust string | Read the stored spelling. | agent_log_segments::audit::progress_rules::audit_status
    fn running(&self) -> bool {
        matches!(audit_status(&self.status), Some(AuditStatus::Running))
    }
    // formal: no decision — Address the captured head's evidence under another generation.
    pub fn head(&self, generation: &str) -> Head {
        let mut head = self.captured_head.clone();
        head.evidence_generation = generation.into();
        head
    }
    // formal: core — Encode progress within its stored size. | BSON | Measure the complete encoded document. | agent_log_segments::audit::rules::record_fits
    pub fn document(&self) -> Result<Document, SandboxStoreError> {
        let row = bson::serialize_to_document(self).map_err(|_| corrupt())?;
        if !record_fits(
            StoredRecord::Progress,
            bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len(),
        ) {
            return Err(corrupt());
        }
        Ok(row)
    }
    // formal: no decision — Encode the exact holder, fence, step and live lease of this writer.
    fn filter(&self, at: i64) -> Document {
        doc! {"_id":&self.id,"format_version":2_i64,"holder":&self.holder,"fence":self.fence,
        "step":self.step,"status":"running","expires_at_ms":{"$gt":at}}
    }
}

// formal: blocked — Name the result of one audit unit. | Layer 2 store error | Decided by rules::unit_report from this view. | agent_log_refusals::a_scan_and_an_audit_name_every_refusal
#[doc(hidden)]
pub fn unit_result(result: &Result<(), SandboxStoreError>) -> UnitResult {
    match result {
        Ok(()) => UnitResult::Promoted,
        Err(SandboxStoreError::Corrupt(_)) => UnitResult::Corrupt,
        Err(SandboxStoreError::SequenceConflict) => UnitResult::SequenceConflict,
        Err(_) => UnitResult::Failed,
    }
}
