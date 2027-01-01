//! Settle one stale turn in one transaction, and confirm it by its receipt.

use std::time::Duration;

use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{execution_authority, OwnershipToken},
    ids::AgentCommandId,
    sandbox::{
        agent_io::AdmittedAgentCommand,
        store::{AgentConversationMutation, SandboxStoreError, StaleTurnSettlement},
        Agent, AgentLogEntry, AgentLogKind, Sandbox,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    options::ReadConcern,
    Client, Collection,
};

use super::{
    evidence::{other_controls, rules::unconfirmed_turn, MAX_DOCUMENT_BYTES, MAX_TURN_ROWS},
    positive, progress,
    proof_budget::ProofBudget,
    rules::{point_row, PointRow},
    ScanError,
};
use crate::agent_commands::records;
use crate::agent_log_codec::{log_event, log_id, read_entry};
use crate::agent_log_segments::{
    read_format, transaction_scope::TransactionScope, TransactionLogError,
};
use crate::compared::rules::{same_values, Compared};
use crate::conversation_checkpoint_storage;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::worktrees::rules::cas_matched_one;
use crate::DOCUMENT_SCHEMA_VERSION;
use cma_kit_mongo::{signed, transactions::is_transient};

pub mod rules;
use rules::{
    apply_answer, approval_step, budget_evidence, command_receipt_terms, event_confirms_receipt,
    every_approval_is_answered, parent_fence_terms, receipt_is_of_this_proof, settled_revision,
    settlement_owner_is_current, source_is_unsettled, term_path, turn_end_position, turn_length,
    ApplyAnswer, ApplyFailure, ApprovalEvent, ApprovalStep, BudgetEvidence, SettlementOwner,
    SettlementTerm, SourceCommand, StoredEvent, StoredReceipt,
};

const RECEIPT: &str = "stale_turn_publication";
const READ_DEADLINE: Duration = Duration::from_secs(1);
const CONFLICT: TransactionLogError = TransactionLogError::Domain(SandboxStoreError::Conflict);

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    proof_sha256: String,
    terminal_seq: i64,
    terminal_at: String,
    budget_key: Option<String>,
}

/// Read the stored records of a settlement.
#[derive(Clone, Copy)]
pub struct SettlementReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    /// Whether this command row still asks for the stop of the source command.
    pub requested_stop: fn(&Document, &Agent, &AdmittedAgentCommand, &AgentCommandId) -> bool,
}

/// The budget row of one turn.
#[derive(Clone, Copy)]
pub struct BudgetReservations {
    /// The ID of the row.
    pub turn_key: fn(&Agent, u64) -> String,
    /// Refuse a row of another turn, or one that is not settled as expected.
    pub validate: fn(&Document, &Agent, u64, bool) -> Result<(), TransactionLogError>,
}

/// The local writers that wait until the settlement has ended.
pub type WriterGuards<'a> = Box<dyn Send + 'a>;

/// Hold the local writers of one Agent.
pub type LockWriters<C> = for<'a> fn(
    &'a C,
    &'a AgentId,
    &'a AgentConversationMutation,
) -> BoxFuture<'a, WriterGuards<'a>>;

/// Size the log segment that the writer will hash, with the bytes that the proof may still read.
pub type SegmentBytes<C> = for<'a, 's> fn(
    &'a C,
    &'a mut TransactionScope<'s>,
    &'a AgentId,
    &'a Document,
    i64,
) -> BoxFuture<'a, Result<i64, TransactionLogError>>;

/// Write the end of the turn, its budget and its response in this transaction.
pub type PublishTurnEnd<C> = for<'a, 's> fn(
    &'a C,
    &'a mut TransactionScope<'s>,
    &'a StaleTurnSettlement,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// What the end of a turn borrows from the application. `C` is its store.
pub struct TurnWriter<'c, C> {
    pub store: &'c C,
    pub lock: LockWriters<C>,
    pub segment_bytes: SegmentBytes<C>,
    pub publish: PublishTurnEnd<C>,
    /// Count the published end of the turn.
    pub published: fn(&[AgentLogEntry], &'static str),
}

/// The collections of one settlement and what the application lends to it.
pub struct SettlementStore<'a, C> {
    pub client: &'a Client,
    pub sandboxes: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
    pub agent_commands: &'a Collection<Document>,
    pub agent_log: &'a Collection<Document>,
    pub model_budget: &'a Collection<Document>,
    /// Whether more than one instance may own Agents.
    pub coordinated: bool,
    /// The instance that runs this process.
    pub instance: Option<&'a str>,
    pub readers: SettlementReaders,
    pub reservations: BudgetReservations,
    pub writer: TurnWriter<'a, C>,
}

/// Decide on the authority that the running work holds, after one live answer of it.
#[doc(hidden)]
// formal: core — Ask the held authority once under the same token, then decide. | Layer 2 authority and its clock | The authority answers whenever the tokens match, also when the instance or the coordination refuses afterwards. Also decided by compared::rules::same_values. | stale_turns::settlement::rules::settlement_owner_is_current
pub fn owner_settles<'a>(
    held: Option<(&'a OwnershipToken, impl FnOnce() -> bool)>,
    token: &'a OwnershipToken,
    coordinated: bool,
    instance: Option<&str>,
) -> bool {
    let live = held.and_then(|(actual, is_current)| {
        let tokens = Compared {
            actual,
            expected: token,
            equal: <OwnershipToken as PartialEq>::eq,
        };
        same_values(tokens).then(is_current)
    });
    settlement_owner_is_current(SettlementOwner {
        coordinated,
        live,
        instance,
        token_instance: &token.instance_id,
    })
}

impl<C: Sync> SettlementStore<'_, C> {
    // formal: core — Settle for the current owner once, and confirm an uncertain commit by its receipt. | MongoDB client, session and task-local ownership | A receipt that exists ends the work before any lock. Also decided by stale_turns::settlement::rules::apply_answer. | stale_turns::settlement::rules::settlement_owner_is_current
    pub async fn settle(
        &self,
        proof: &StaleTurnSettlement,
        budget: &mut ProofBudget,
    ) -> Result<(), SandboxStoreError> {
        let token = proof.ownership();
        let authority = execution_authority();
        let held = authority
            .as_deref()
            .map(|held| (&held.token, || held.is_current()));
        if !owner_settles(held, token, self.coordinated, self.instance) {
            return Err(SandboxStoreError::Conflict);
        }
        drop(authority);
        let (_, event) = terminal_event(proof).map_err(store_error)?;
        if self.confirm(proof, None, budget).await? {
            log_confirmation(proof, event.seq, "existing_receipt");
            return Ok(());
        }
        let _writers =
            (self.writer.lock)(self.writer.store, &token.agent_id, proof.mutation()).await;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let applied = Box::pin(self.apply(proof, &mut scope, budget)).await;
        let session = scope.release();
        if let Err(error) = applied {
            if let Err(error) = session.abort_guarded().await {
                tracing::warn!(target: "cma::store::stale_turns::settlement", %error, "stale-turn transaction abort unconfirmed");
            }
            return Err(failed(error, Some(budget.remaining())));
        }
        match commit_transaction(session).await {
            CommitOutcome::Committed => {
                log_confirmation(proof, event.seq, "committed");
                (self.writer.published)(&proof.checkpoint().outcome.appended, "committed");
                Ok(())
            }
            CommitOutcome::Unknown(_) => {
                // A default snapshot can select a point before the commit.
                // Use its operation time when available, then allow later
                // progress to confirm a receipt absent from that snapshot.
                let operation_time = session.operation_time();
                let confirmed = if let Some(time) = operation_time {
                    self.confirm(proof, Some(time), budget).await?
                } else {
                    false
                };
                if confirmed || self.confirm(proof, None, budget).await? {
                    log_confirmation(proof, event.seq, "reconciled");
                    (self.writer.published)(&proof.checkpoint().outcome.appended, "reconciled");
                    Ok(())
                } else {
                    Err(unavailable("stale-turn commit outcome unconfirmed"))
                }
            }
            CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
            CommitOutcome::Failed(error) => Err(unavailable(error)),
        }
    }

    // formal: core — Compare every observed record, fence the parent, end the turn and write its receipt, all in one transaction. | MongoDB transaction and domain equality | The application validates the budget row before and after its writer. Also decided by stale_turns::settlement::rules::settled_revision, stale_turns::evidence::rules::unconfirmed_turn, worktrees::rules::cas_matched_one. | stale_turns::settlement::rules::source_is_unsettled
    async fn apply(
        &self,
        proof: &StaleTurnSettlement,
        scope: &mut TransactionScope<'_>,
        budget: &mut ProofBudget,
    ) -> Result<(), TransactionLogError> {
        let parent = proof.parent();
        let agent = &proof.snapshot().agent;
        let command = proof.command();
        let id = &command.receipt.envelope.command_id;
        let row = read_scoped(scope, self.agent_commands, id.as_str(), budget)
            .await?
            .ok_or(CONFLICT)?;
        let stored = records::read(&row).map_err(|_| CONFLICT)?;
        let source = SourceCommand {
            command: Compared {
                actual: &stored,
                expected: command,
                equal: <AdmittedAgentCommand as PartialEq>::eq,
            },
            has_receipt: row.contains_key(RECEIPT),
            is_sealed: row.contains_key("channel_history_seal"),
        };
        if !source_is_unsettled(source) {
            return Err(CONFLICT);
        }
        let row = read_scoped(scope, self.sandboxes, parent.id.as_str(), budget)
            .await?
            .ok_or(CONFLICT)?;
        if (self.readers.sandbox)(&row)? != *parent {
            return Err(CONFLICT);
        }
        // This transaction writes all three rows shared with targeted control
        // admission: the Agent, the Sandbox and the original response command.
        let locked = scope
            .update_one(
                self.sandboxes,
                parent_fence_filter(parent.id.as_str(), parent.revision)?,
                doc! {"$inc": {"stale_turn_parent_fence": 1_i64}},
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        if !cas_matched_one(locked.matched_count) {
            return Err(CONFLICT);
        }
        if let Some(stop) = proof.interrupt() {
            let row = read_scoped(scope, self.agent_commands, stop.as_str(), budget)
                .await?
                .ok_or(CONFLICT)?;
            if !(self.readers.requested_stop)(&row, agent, command, stop) {
                return Err(CONFLICT);
            }
        }
        let active = agent.conversation.active_turn;
        let unconfirmed = unconfirmed_turn(true, proof.never_received(), active);
        let pending = scope
            .find_projected(
                self.agent_commands,
                other_controls(&agent.id, proof.interrupt(), unconfirmed),
                doc! {"_id": 0, "found": {"$literal": true}},
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        if pending.is_some() {
            return Err(CONFLICT);
        }
        let row = read_scoped(scope, self.agents, agent.id.as_str(), budget)
            .await?
            .ok_or(CONFLICT)?;
        let actual_agent = (self.readers.agent)(&row)?;
        let checkpoint = conversation_checkpoint_storage::read(&row)?;
        if actual_agent != *agent || checkpoint.as_ref() != proof.snapshot().checkpoint.as_ref() {
            return Err(CONFLICT);
        }
        let ordinary = read_format(&row)?.is_none();
        let segment_bytes = if ordinary {
            0
        } else {
            budget
                .with_writer((self.writer.segment_bytes)(
                    self.writer.store,
                    scope,
                    &agent.id,
                    &row,
                    budget.remaining(),
                ))
                .await?
        };
        if segment_bytes > 0 {
            budget.charge(segment_bytes).map_err(proof_read_error)?;
        }
        if ordinary {
            // Charge the exact key used by the ordinary integrity reader.
            let tail = scope
                .find_projected(
                    self.agent_log,
                    doc! {"_id": log_id(&agent.id, agent.conversation.last_seq)},
                    doc! {"_id": 0, "proof_bytes": {"$bsonSize": "$$ROOT"}},
                )
                .await
                .map_err(TransactionLogError::Driver)?
                .ok_or(CONFLICT)?;
            budget.charge_row(&tail).map_err(proof_read_error)?;
        }
        let (turn, event) = terminal_event(proof)?;
        self.require_no_approvals(proof, turn, scope, budget)
            .await?;
        let key = (self.reservations.turn_key)(agent, turn);
        let reservation = read_scoped(scope, self.model_budget, &key, budget).await?;
        if let Some(row) = &reservation {
            // A pending budget stop already has its own failure disposition.
            (self.reservations.validate)(row, agent, turn, false)?;
        }
        let published = (self.writer.publish)(self.writer.store, scope, proof);
        Box::pin(budget.with_writer(published)).await?;
        let budget_key = if reservation.is_some() {
            let row = read_scoped(scope, self.model_budget, &key, budget)
                .await?
                .ok_or(CONFLICT)?;
            (self.reservations.validate)(&row, agent, turn, true)?;
            Some(key)
        } else {
            None
        };
        let receipt = Receipt {
            version: 1,
            proof_sha256: proof.proof_sha256().to_owned(),
            terminal_seq: signed(event.seq, "stale-turn terminal sequence")
                .map_err(|_| CONFLICT)?,
            terminal_at: event.appended_at.clone(),
            budget_key,
        };
        let receipt = mongodb::bson::serialize_to_document(&receipt).map_err(|_| CONFLICT)?;
        // Ledger transitions $set their own fields and preserve this sidecar.
        // The same transaction settles the targeted cancellation and advances
        // its original response exactly once before attaching this receipt.
        let revision =
            settled_revision(command.revision, proof.interrupt().is_some()).ok_or(CONFLICT)?;
        let updated = scope
            .update_one(
                self.agent_commands,
                command_receipt_filter(id.as_str(), revision)?,
                doc! {"$set": {RECEIPT: receipt}},
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        if !cas_matched_one(updated.matched_count) {
            return Err(CONFLICT);
        }
        Ok(())
    }

    // formal: core — Read the whole open turn and refuse a gap, an end or an open approval. | MongoDB transaction and BSON rows | The budget charges every row before it is read. Also decided by stale_turns::settlement::rules::turn_length, stale_turns::settlement::rules::approval_step. | stale_turns::settlement::rules::every_approval_is_answered
    async fn require_no_approvals(
        &self,
        proof: &StaleTurnSettlement,
        turn: u64,
        scope: &mut TransactionScope<'_>,
        budget: &mut ProofBudget,
    ) -> Result<(), TransactionLogError> {
        let agent = &proof.snapshot().agent;
        let head = agent.conversation.last_seq;
        let length = turn_length(turn, head, MAX_TURN_ROWS).ok_or(CONFLICT)?;
        let history = scope
            .find_projected_page(
                self.agent_log,
                doc! {
                    "agent_id": agent.id.as_str(),
                    "seq": {
                        "$gte": signed(turn, "stale-turn start").map_err(|_| CONFLICT)?,
                        "$lte": signed(head, "stale-turn head").map_err(|_| CONFLICT)?,
                    },
                },
                doc! {"seq": 1},
                length as u32,
                Some(progress::projection()),
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        if history.len() != length as usize {
            return Err(CONFLICT);
        }
        let mut approvals = Vec::new();
        for (offset, row) in history.iter().enumerate() {
            budget.charge_row(row).map_err(proof_read_error)?;
            let kind = row.get_str("kind").map_err(|_| CONFLICT)?;
            if positive(row, "seq") != Some(turn + offset as u64) {
                return Err(CONFLICT);
            }
            match approval_step(kind, offset) {
                step @ (ApprovalStep::Open | ApprovalStep::Close) => {
                    approvals.push(ApprovalEvent {
                        step,
                        approval: row.get_str("approval").map_err(|_| CONFLICT)?,
                    })
                }
                ApprovalStep::Keep => {}
                ApprovalStep::Refuse => return Err(CONFLICT),
            }
        }
        if !every_approval_is_answered(&approvals) {
            return Err(CONFLICT);
        }
        Ok(())
    }

    // Both log formats retain the exact event row. The receipt and the budget
    // identity survive an ordinary command projection or later checkpoint.
    // formal: core — Accept a receipt only with its terminal event and its settled budget row, in one snapshot. | MongoDB snapshot session and BSON rows | No receipt is no confirmation. Also decided by stale_turns::settlement::rules::event_confirms_receipt, stale_turns::settlement::rules::budget_evidence. | stale_turns::settlement::rules::receipt_is_of_this_proof
    async fn confirm(
        &self,
        proof: &StaleTurnSettlement,
        at: Option<Timestamp>,
        budget: &mut ProofBudget,
    ) -> Result<bool, SandboxStoreError> {
        let (turn, event) = terminal_event(proof).map_err(store_error)?;
        let agent = &proof.snapshot().agent;
        let id = &proof.command().receipt.envelope.command_id;
        let snapshot = self.client.start_session().snapshot(true);
        let mut session = match at {
            Some(at) => snapshot.snapshot_time(at),
            None => snapshot,
        }
        .await
        .map_err(unavailable)?;
        let row = self
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let row = row
            .map(|row| budget.take_row(row))
            .transpose()
            .map_err(unavailable)?;
        let Some(value) = row.and_then(|row| row.get(RECEIPT).cloned()) else {
            return Ok(false);
        };
        let receipt: Receipt = mongodb::bson::deserialize_from_bson(value).map_err(unavailable)?;
        let key = (self.reservations.turn_key)(agent, turn);
        let recorded = StoredReceipt {
            version: receipt.version,
            proof: &receipt.proof_sha256,
            terminal: receipt.terminal_seq,
            budget_key: receipt.budget_key.as_deref(),
        };
        if !receipt_is_of_this_proof(recorded, proof.proof_sha256(), event.seq, &key) {
            return Err(SandboxStoreError::Conflict);
        }
        let stored = self
            .agent_log
            .find_one(doc! {"_id": log_id(&agent.id, event.seq)})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let stored = stored
            .map(|row| budget.take_row(row))
            .transpose()
            .map_err(unavailable)?;
        let entry = stored.as_ref().map(read_entry).transpose()?;
        let confirmed = match &entry {
            Some(entry) => {
                let stored = StoredEvent {
                    agent: entry.agent_id.as_str(),
                    sequence: entry.seq,
                    kind: Compared {
                        actual: &entry.kind,
                        expected: &event.kind,
                        equal: <AgentLogKind as PartialEq>::eq,
                    },
                    at: &entry.appended_at,
                };
                event_confirms_receipt(stored, agent.id.as_str(), event.seq, &receipt.terminal_at)
            }
            None => false,
        };
        if !confirmed {
            return Err(unavailable(
                "stale-turn receipt has no matching terminal event",
            ));
        }
        let reservation = self
            .model_budget
            .find_one(doc! {"_id": &key})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let reservation = reservation
            .map(|row| budget.take_row(row))
            .transpose()
            .map_err(unavailable)?;
        match budget_evidence(receipt.budget_key, reservation) {
            BudgetEvidence::Check(row) => {
                (self.reservations.validate)(&row, agent, turn, true).map_err(store_error)?
            }
            BudgetEvidence::Unused => {}
            BudgetEvidence::Contradiction => {
                return Err(unavailable(
                    "stale-turn receipt has no matching budget state",
                ))
            }
        }
        Ok(true)
    }
}

// formal: no decision — Log one confirmed settlement.
fn log_confirmation(proof: &StaleTurnSettlement, terminal_seq: u64, confirmation: &'static str) {
    tracing::info!(
        target: "cma::store::stale_turns::settlement",
        command_id = %proof.command().receipt.envelope.command_id,
        terminal_seq,
        confirmation,
        "Stale turn publication confirmed"
    );
}

// formal: core — Write each term under its stored path with its observed value. | BSON Document | Each caller decides which terms apply. | stale_turns::settlement::rules::term_path
fn settlement_filter(terms: &[SettlementTerm], id: &str, revision: i64) -> Document {
    let mut filter = Document::new();
    for term in terms {
        let value = match term {
            SettlementTerm::Id => Bson::from(id),
            SettlementTerm::Version => Bson::from(DOCUMENT_SCHEMA_VERSION),
            SettlementTerm::Revision => Bson::from(revision),
            SettlementTerm::Absent(_) => doc! {"$exists": false}.into(),
        };
        filter.insert(term_path(*term), value);
    }
    filter
}

// formal: core — Select the Sandbox at its observed revision. | BSON Document | stale_turns::settlement::settlement_filter writes the terms. | stale_turns::settlement::rules::parent_fence_terms
pub fn parent_fence_filter(id: &str, revision: u64) -> Result<Document, TransactionLogError> {
    let revision = signed(revision, "stale-turn parent revision").map_err(|_| CONFLICT)?;
    Ok(settlement_filter(&parent_fence_terms(), id, revision))
}

// formal: core — Select the command at its settled revision, without a receipt and without a history seal. | BSON Document | stale_turns::settlement::settlement_filter writes the terms. | stale_turns::settlement::rules::command_receipt_terms
pub fn command_receipt_filter(id: &str, revision: u64) -> Result<Document, TransactionLogError> {
    let revision = signed(revision, "stale-turn command revision").map_err(|_| CONFLICT)?;
    Ok(settlement_filter(&command_receipt_terms(), id, revision))
}

// formal: core — Read one row under the remaining proof budget. | MongoDB driver | Return the driver's failure first. Only a row that was returned is charged. | stale_turns::rules::point_row
async fn read_scoped(
    scope: &mut TransactionScope<'_>,
    collection: &Collection<Document>,
    id: &str,
    budget: &mut ProofBudget,
) -> Result<Option<Document>, TransactionLogError> {
    let row = scope
        .find_projected(
            collection,
            doc! {"_id": id},
            budget.projection(MAX_DOCUMENT_BYTES),
        )
        .await
        .map_err(TransactionLogError::Driver)?;
    match point_row(Some(&*budget), row) {
        PointRow::Missing => Ok(None),
        PointRow::Charged(budget, row) => budget.take_row(row).map(Some).map_err(proof_read_error),
        PointRow::Plain(_) => Err(proof_read_error(ScanError::Invalid)),
    }
}

// formal: no decision — Report a failed budgeted read as unavailable.
fn proof_read_error(error: ScanError) -> TransactionLogError {
    TransactionLogError::Domain(unavailable(error))
}

// formal: core — Find the event of the proof that ends its turn. | Domain event | The shared translation of the log codec names each event with its turn, and the rule gives the place of the first match. | stale_turns::settlement::rules::turn_end_position
fn terminal_event(
    proof: &StaleTurnSettlement,
) -> Result<(u64, &AgentLogEntry), TransactionLogError> {
    let turn = proof
        .snapshot()
        .agent
        .conversation
        .active_turn
        .ok_or(CONFLICT)?;
    let appended = &proof.checkpoint().outcome.appended;
    let events: Vec<_> = appended
        .iter()
        .map(|event| log_event(&event.kind))
        .collect();
    turn_end_position(&events, turn, proof.interrupt().is_some())
        .and_then(|at| appended.get(at))
        .map(|event| (turn, event))
        .ok_or(CONFLICT)
}

// formal: no decision — Answer a failure for which the read budget is no reason.
fn store_error(error: TransactionLogError) -> SandboxStoreError {
    failed(error, None)
}

// formal: core — Keep a refusal, and report a driver error as a conflict or as unavailable. | MongoDB driver error | The Kit reads the label of the driver error. | stale_turns::settlement::rules::apply_answer
fn failed(error: TransactionLogError, remaining: Option<i64>) -> SandboxStoreError {
    let failure = match &error {
        TransactionLogError::Domain(_) => ApplyFailure::Refused,
        TransactionLogError::Driver(error) => ApplyFailure::Driver {
            transient: is_transient(error),
        },
    };
    match (apply_answer(failure, remaining), error) {
        (ApplyAnswer::SpentBudget, _) => unavailable(ScanError::ProofBudget),
        (ApplyAnswer::Conflict, _) => SandboxStoreError::Conflict,
        (_, TransactionLogError::Domain(error)) => error,
        (_, TransactionLogError::Driver(error)) => unavailable(error),
    }
}

// formal: no decision — Report the failure as unavailable.
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
