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
    evidence::{other_controls, rules::unconfirmed_turn},
    progress::TurnReading,
    rules::TurnKey,
};
use crate::agent_commands::records;
use crate::agent_log_codec::{log_event, log_id, read_entry};
use crate::agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError};
use crate::compared::rules::{same_values, Compared};
use crate::conversation_checkpoint_storage;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::DOCUMENT_SCHEMA_VERSION;
use cma_kit_mongo::{signed, transactions::is_transient};

pub mod rules;
use rules::{
    apply_answer, apply_stale_turn, budget_evidence, command_receipt_terms, event_confirms_receipt,
    parent_fence_terms, receipt_is_of_this_proof, settled_revision, settlement_owner_is_current,
    source_is_unsettled, term_path, turn_end_position, ApplyAnswer, ApplyFailure, BudgetEvidence,
    SettlementAction, SettlementOwner, SettlementStep, SettlementTerm, SourceCommand, StoredEvent,
    StoredReceipt,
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
        reading: &TurnReading,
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
        if self.confirm(proof, None).await? {
            log_confirmation(proof, event.seq, "existing_receipt");
            return Ok(());
        }
        let _writers =
            (self.writer.lock)(self.writer.store, &token.agent_id, proof.mutation()).await;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let applied = Box::pin(self.apply(proof, &mut scope, reading)).await;
        let session = scope.release();
        if let Err(error) = applied {
            if let Err(error) = session.abort_guarded().await {
                tracing::warn!(target: "cma::store::stale_turns::settlement", %error, "stale-turn transaction abort unconfirmed");
            }
            return Err(store_error(error));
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
                    self.confirm(proof, Some(time)).await?
                } else {
                    false
                };
                if confirmed || self.confirm(proof, None).await? {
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

    // formal: core — Refuse at the first changed turn, command, parent, control, Agent, checkpoint, log, budget or receipt and preserve the transaction order. | MongoDB driver and counts, BSON codecs, Layer 2 aggregate equality, exact-Stop and budget validation callbacks | A missing or changed record produces Conflict. Original decoder and writer errors still pass through their original boundary. Also decided by stale_turns::settlement::rules::turn_end_position, stale_turns::rules::history_settles, stale_turns::settlement::rules::source_is_unsettled, stale_turns::settlement::rules::settled_revision, stale_turns::evidence::rules::unconfirmed_turn. | stale_turns::settlement::rules::apply_stale_turn
    async fn apply(
        &self,
        proof: &StaleTurnSettlement,
        scope: &mut TransactionScope<'_>,
        reading: &TurnReading,
    ) -> Result<(), TransactionLogError> {
        // A refusal aborts before the next database effect.
        macro_rules! next {
            ($step:expr => $advance:ident) => {
                let SettlementAction::$advance = next!($step) else {
                    unreachable!("the rule returned an action for another step")
                };
            };
            ($step:expr) => {
                match apply_stale_turn($step) {
                    SettlementAction::Conflict => return Err(CONFLICT),
                    action => action,
                }
            };
        }

        let parent = proof.parent();
        let agent = &proof.snapshot().agent;
        let command = proof.command();
        let id = &command.receipt.envelope.command_id;
        let SettlementAction::LocateTerminal(turn) =
            next!(SettlementStep::ActiveTurn(agent.conversation.active_turn))
        else {
            unreachable!("the settlement rule accepted an active turn")
        };
        let event = terminal_event_for_turn(proof, turn);
        next!(SettlementStep::Terminal(event.is_some()) => ReadHistory);
        let event = event.expect("the settlement rule found a terminal event");
        let head = agent.conversation.last_seq;
        let ended = TurnKey {
            agent: agent.id.as_str(),
            command: id.as_str(),
            turn,
        };
        next!(SettlementStep::History(reading.settles(ended, head)) => ReadSource);
        let row = read_scoped(scope, self.agent_commands, id.as_str()).await?;
        next!(SettlementStep::SourceRow(row.is_some()) => DecodeSource);
        let row = row.expect("the settlement rule selected a source row");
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
        next!(SettlementStep::SourceUnsettled(source_is_unsettled(source)) => ReadParent);
        let row = read_scoped(scope, self.sandboxes, parent.id.as_str()).await?;
        next!(SettlementStep::ParentRow(row.is_some()) => DecodeParent);
        let row = row.expect("the settlement rule selected a parent row");
        next!(SettlementStep::ParentMatches(
            !((self.readers.sandbox)(&row)? != *parent)
        ) => FenceParent);
        // This transaction writes all three rows shared with targeted control
        // admission: the Agent, the Sandbox and the original response command.
        // The reading of the log is from before it. A new log row changes the
        // Agent, and the erasure of an account waits for a retired Sandbox, so
        // the comparison of both whole rows keeps that reading current.
        let locked = scope
            .update_one(
                self.sandboxes,
                parent_fence_filter(parent.id.as_str(), parent.revision)?,
                doc! {"$inc": {"stale_turn_parent_fence": 1_i64}},
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        next!(SettlementStep::ParentFence(locked.matched_count) => CheckStop);
        let interrupt = proof.interrupt();
        if let SettlementAction::ReadStop =
            next!(SettlementStep::StopRequested(interrupt.is_some()))
        {
            let stop = interrupt.expect("the settlement rule selected a Stop");
            let row = read_scoped(scope, self.agent_commands, stop.as_str()).await?;
            next!(SettlementStep::StopRow(row.is_some()) => CheckStopIdentity);
            let row = row.expect("the settlement rule selected a Stop row");
            next!(SettlementStep::StopMatches((self.readers.requested_stop)(
                &row, agent, command, stop
            )) => ReadControls);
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
        next!(SettlementStep::PendingControls(pending.is_some()) => ReadAgent);
        let row = read_scoped(scope, self.agents, agent.id.as_str()).await?;
        next!(SettlementStep::AgentRow(row.is_some()) => DecodeAgent);
        let row = row.expect("the settlement rule selected an Agent row");
        let actual_agent = (self.readers.agent)(&row)?;
        let checkpoint = conversation_checkpoint_storage::read(&row)?;
        next!(SettlementStep::AgentMatches(!(actual_agent != *agent)) => CheckCheckpoint);
        next!(SettlementStep::CheckpointMatches(
            !(checkpoint.as_ref() != proof.snapshot().checkpoint.as_ref())
        ) => ReadLastLog);
        let last = log_id(&agent.id, head);
        let last = scope
            .find_projected(self.agent_log, doc! {"_id": last}, doc! {"_id": 1})
            .await
            .map_err(TransactionLogError::Driver)?;
        next!(SettlementStep::LastLogRow(last.is_some()) => ReadBudget);
        let key = (self.reservations.turn_key)(agent, turn);
        let reservation = read_scoped(scope, self.model_budget, &key).await?;
        if let SettlementAction::ValidateOriginalBudget =
            next!(SettlementStep::OriginalBudget(reservation.is_some()))
        {
            // A pending budget stop already has its own failure disposition.
            let row = reservation
                .as_ref()
                .expect("the settlement rule selected the original budget row");
            (self.reservations.validate)(row, agent, turn, false)?;
        }
        (self.writer.publish)(self.writer.store, scope, proof).await?;
        let budget_key = if let SettlementAction::ReadSettledBudget =
            next!(SettlementStep::Published(reservation.is_some()))
        {
            let row = read_scoped(scope, self.model_budget, &key).await?;
            next!(SettlementStep::SettledBudgetRow(row.is_some()) => ValidateSettledBudget);
            let row = row.expect("the settlement rule selected the settled budget row");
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
        let SettlementAction::WriteReceipt(revision) = next!(SettlementStep::ReceiptRevision(
            settled_revision(command.revision, proof.interrupt().is_some())
        )) else {
            unreachable!("the settlement rule accepted a receipt revision")
        };
        let updated = scope
            .update_one(
                self.agent_commands,
                command_receipt_filter(id.as_str(), revision)?,
                doc! {"$set": {RECEIPT: receipt}},
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        next!(SettlementStep::ReceiptWrite(updated.matched_count) => Complete);
        Ok(())
    }

    // Both log formats retain the exact event row. The receipt and the budget
    // identity survive an ordinary command projection or later checkpoint.
    // formal: core — Accept a receipt only with its terminal event and its settled budget row, in one snapshot. | MongoDB snapshot session and BSON rows | No receipt is no confirmation. Also decided by stale_turns::settlement::rules::event_confirms_receipt, stale_turns::settlement::rules::budget_evidence. | stale_turns::settlement::rules::receipt_is_of_this_proof
    async fn confirm(
        &self,
        proof: &StaleTurnSettlement,
        at: Option<Timestamp>,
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
            .projection(doc! {"_id": 0, RECEIPT: 1})
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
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
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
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
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_DEADLINE)
            .session(&mut session)
            .await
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

// formal: no decision — Read one whole row in this transaction.
async fn read_scoped(
    scope: &mut TransactionScope<'_>,
    collection: &Collection<Document>,
    id: &str,
) -> Result<Option<Document>, TransactionLogError> {
    scope
        .find_one(collection, doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)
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
    terminal_event_for_turn(proof, turn)
        .map(|event| (turn, event))
        .ok_or(CONFLICT)
}

// formal: core — Select the proof event that ended this exact turn. | Layer 2 AgentLogKind and slice access | Translate each event with the shared log codec, then carry the original row at the proved position. | stale_turns::settlement::rules::turn_end_position
fn terminal_event_for_turn(proof: &StaleTurnSettlement, turn: u64) -> Option<&AgentLogEntry> {
    let appended = &proof.checkpoint().outcome.appended;
    let events: Vec<_> = appended
        .iter()
        .map(|event| log_event(&event.kind))
        .collect();
    turn_end_position(&events, turn, proof.interrupt().is_some()).and_then(|at| appended.get(at))
}

// formal: core — Keep a refusal, and report a driver error as a conflict or as unavailable. | MongoDB driver error | The Kit reads the label of the driver error. | stale_turns::settlement::rules::apply_answer
fn store_error(error: TransactionLogError) -> SandboxStoreError {
    let failure = match &error {
        TransactionLogError::Domain(_) => ApplyFailure::Refused,
        TransactionLogError::Driver(error) => ApplyFailure::Driver {
            transient: is_transient(error),
        },
    };
    match (apply_answer(failure), error) {
        (ApplyAnswer::Conflict, _) => SandboxStoreError::Conflict,
        (_, TransactionLogError::Domain(error)) => error,
        (_, TransactionLogError::Driver(error)) => unavailable(error),
    }
}

// formal: no decision — Report the failure as unavailable.
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
