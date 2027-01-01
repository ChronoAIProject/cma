//! The evidence of one command in an Agent log of the older form.

use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, AgentCommand, CommandDispatch, CommandEvidence, CommandLedgerError,
    },
    store::SandboxStoreError,
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

use super::{reconciliation_filter::Reason, ApplyError};
use crate::{
    agent_log_codec::read_entry,
    agent_log_segments::{
        conversation::ConversationReceipt,
        log_store::AgentLogs,
        read_observation::{ReadObservation as _, ReadPort},
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_proof::trusted_summary,
        scan_options::COMPLETE_SCAN_BATCH,
        scan_telemetry::{
            cooperative_budget::CooperativeBudget, execution_sections::MonotonicClock, ScanCaller,
        },
    },
};

#[doc(hidden)]
pub mod rules;

use rules::{
    damage_blocks, entry_contradicts, evidence_failure, fold_outcome, fold_step, prefix_step,
    suffix_continues, Delivery, DeliveryState, DispatchPlace, EvidenceEntry, EvidenceFailure,
    FoldOutcome, FoldStep, LogFailure, PrefixStep, PublishedLog, SentDispatch, TurnStart,
};

/// Why the evidence of a command could not be read.
pub enum EvidenceError {
    Apply(ApplyError),
    Block(Reason),
    LegacyContradiction(u64),
}

impl From<CommandLedgerError> for EvidenceError {
    // formal: core — Block a damaged command and return every other refusal. | Rust | Wrap the ledger's own error without changing it. | agent_commands::legacy_evidence::rules::damage_blocks
    fn from(error: CommandLedgerError) -> Self {
        if damage_blocks(error == CommandLedgerError::Corrupt) {
            Self::Block(Reason::EvidenceRead)
        } else {
            Self::Apply(error.into())
        }
    }
}

impl From<mongodb::error::Error> for EvidenceError {
    // formal: no decision — Wrap the driver's own error without changing it.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Apply(error.into())
    }
}

// formal: core — Report why a log read failed, or block the command under that reason. | MongoDB driver error and Layer 2 store error | Name the refusal for the rule and keep a driver error as it is. | agent_commands::legacy_evidence::rules::evidence_failure
pub fn evidence_error(error: TransactionLogError, whole_log: bool) -> EvidenceError {
    let error = match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => return error.into(),
    };
    match evidence_failure(log_failure(&error), whole_log) {
        EvidenceFailure::CapacityBlock => EvidenceError::Block(Reason::EvidenceCapacity),
        EvidenceFailure::MissingBlock => EvidenceError::Block(Reason::MissingEvidence),
        EvidenceFailure::UnreadableBlock => EvidenceError::Block(Reason::EvidenceRead),
        EvidenceFailure::Conflict => EvidenceError::Apply(CommandLedgerError::Conflict.into()),
        EvidenceFailure::Unavailable => {
            EvidenceError::Apply(CommandLedgerError::Unavailable.into())
        }
    }
}

// formal: no decision — Name the store's refusal for the rule.
pub(super) fn log_failure(error: &SandboxStoreError) -> LogFailure {
    match error {
        SandboxStoreError::AgentLogCapacityExceeded => LogFailure::Capacity,
        SandboxStoreError::NotFound => LogFailure::NotFound,
        SandboxStoreError::SequenceConflict => LogFailure::Gap,
        SandboxStoreError::Conflict | SandboxStoreError::CaptureAdvanced => LogFailure::Conflict,
        SandboxStoreError::Corrupt(_) => LogFailure::Corrupt,
        _ => LogFailure::Other,
    }
}

// formal: no decision — Name the delivery that this entry records, with the wire tag of its operation.
pub(super) fn logged_delivery(entry: &AgentLogEntry) -> Option<Delivery<'static>> {
    let AgentLogKind::OperationDeliveryChanged {
        operation_sequence,
        operation,
        state,
    } = &entry.kind
    else {
        return None;
    };
    Some(Delivery {
        operation: *operation_sequence,
        kind: operation.wire_tag(),
        state: match state {
            AgentOperationDelivery::DispatchFenced => DeliveryState::DispatchFenced,
            AgentOperationDelivery::ExecutionObserved => DeliveryState::ExecutionObserved,
            AgentOperationDelivery::WriteConfirmed
            | AgentOperationDelivery::PreWriteFailed
            | AgentOperationDelivery::RecoveryRequired
            | AgentOperationDelivery::RuntimeLost => DeliveryState::Other,
        },
    })
}

// formal: no decision — Name what this entry says about a delivery or the start of a turn.
#[doc(hidden)]
pub fn evidence_entry(entry: &AgentLogEntry) -> EvidenceEntry<'_> {
    EvidenceEntry {
        sequence: entry.seq,
        appended_at: &entry.appended_at,
        delivery: logged_delivery(entry),
        turn_start: match &entry.kind {
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                ..
            } => Some(TurnStart {
                turn: *turn_sequence,
                origin: origin_key.as_deref(),
            }),
            _ => None,
        },
    }
}

struct Fold<'a> {
    dispatch: &'a CommandDispatch,
    operation: AgentOperationKind,
    message_origin: Option<String>,
    evidence: CommandEvidence,
    contradiction: Option<u64>,
    unusable: bool,
}

impl<'a> Fold<'a> {
    // formal: no decision — Keep what the entries of this dispatch must name.
    fn new(
        command: &AdmittedAgentCommand,
        dispatch: &'a CommandDispatch,
        evidence: CommandEvidence,
    ) -> Self {
        let envelope = &command.receipt.envelope;
        Self {
            dispatch,
            operation: envelope.command.kind(),
            message_origin: matches!(envelope.command, AgentCommand::Message { .. })
                .then(|| format!("command:{}", envelope.command_id)),
            evidence,
            contradiction: None,
            unusable: false,
        }
    }

    /// Both readers finish validating the sequence interval before using the
    /// result. Only an intrinsically contradictory point supports a row fence.
    // formal: core — Fold one entry, or keep the first one that contradicts the dispatch. | Layer 2 command evidence | Compare the entry with the dispatch and the turn of this command. Also decided by agent_commands::legacy_evidence::rules::entry_contradicts. | agent_commands::legacy_evidence::rules::fold_step
    fn observe(&mut self, entry: &AgentLogEntry) {
        let sent = SentDispatch {
            operation: self.dispatch.operation_sequence,
            turn: self.dispatch.turn_sequence,
            fenced_at: &self.dispatch.fenced_at,
            kind: self.operation.wire_tag(),
            origin: self.message_origin.as_deref(),
        };
        let contradicts = entry_contradicts(evidence_entry(entry), sent);
        match fold_step(self.contradiction.is_some(), self.unusable, contradicts) {
            FoldStep::Skip => {}
            FoldStep::Contradict => self.contradiction = Some(entry.seq),
            FoldStep::Observe => self.unusable = self.evidence.observe(entry).is_err(),
        }
    }

    // formal: core — Return the evidence, or why this log cannot give any. | Rust | The complete interval was read before this call. | agent_commands::legacy_evidence::rules::fold_outcome
    fn finish(self) -> Result<CommandEvidence, EvidenceError> {
        match fold_outcome(self.contradiction, self.unusable) {
            FoldOutcome::Contradiction(sequence) => {
                Err(EvidenceError::LegacyContradiction(sequence))
            }
            FoldOutcome::Unreadable => Err(EvidenceError::Block(Reason::EvidenceRead)),
            FoldOutcome::Evidence => Ok(self.evidence),
        }
    }
}

/// Read the evidence of a dispatched command on the caller's session.
// formal: core — Read the log after a proven prefix, or the whole log when there is none. | MongoDB driver and Agent log proof | Ask for the proof only when this transaction has not published the prefix; the proof may quarantine a damaged log. | agent_commands::legacy_evidence::rules::prefix_step
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    agent_row: &Document,
    command: &AdmittedAgentCommand,
    publication: Option<&ConversationReceipt>,
    session: &mut ClientSession,
) -> Result<CommandEvidence, EvidenceError> {
    let envelope = &command.receipt.envelope;
    let dispatch = command
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    let place = DispatchPlace {
        message: matches!(envelope.command, AgentCommand::Message { .. }),
        first_message: envelope.is_first_message(),
        operation: dispatch.operation_sequence,
        turn: dispatch.turn_sequence,
        last_seq: agent.conversation.last_seq,
    };
    // The fresh legacy publication has already proved its prefix in this transaction.
    // A longer response still needs only the suffix after that same proven prefix.
    let published = publication.map(|receipt| PublishedLog {
        segmented: receipt.segmented.is_some(),
        same_agent: &receipt.agent == agent,
    });
    let mut step = prefix_step(place, published, None);
    if step == PrefixStep::Prove {
        let caller = ScanCaller::CommandReconciliation;
        let proof = trusted_summary(store, agent, agent_row, caller, session, false)
            .await
            .map_err(|error| evidence_error(error, false))?;
        step = prefix_step(place, published, Some(proof.is_some()));
    }
    match step {
        PrefixStep::Suffix => {
            let evidence = CommandEvidence::from_trusted_message_prefix(command)?;
            let fold = Fold::new(command, dispatch, evidence);
            read_suffix(store, agent, fold, session).await
        }
        PrefixStep::Whole | PrefixStep::Prove => {
            let fold = Fold::new(command, dispatch, CommandEvidence::new(command)?);
            read_whole(store, agent, fold, session).await
        }
    }
}

// formal: core — Fold the entries from the dispatch to the end of the stored log. | MongoDB driver, BSON and read accounting | Read in sequence order and give way between entries; an unreadable entry blocks before its place is compared. | agent_commands::legacy_evidence::rules::suffix_continues
async fn read_suffix<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    mut fold: Fold<'_>,
    session: &mut ClientSession,
) -> Result<CommandEvidence, EvidenceError> {
    let first = fold.dispatch.operation_sequence;
    let mut observation = P::find(store.agent_log.name());
    let mut rows = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find(doc! { "agent_id": agent.id.as_str(), "seq": { "$gte": first as i64 } })
        .sort(doc! { "seq": 1 })
        .batch_size(COMPLETE_SCAN_BATCH)
        .session(&mut *session)
        .await?;
    let mut expected = first..=agent.conversation.last_seq;
    let mut budget = CooperativeBudget::new(store.cooperation, MonotonicClock);
    while let Some(raw) = rows.stream(&mut *session).try_next().await? {
        observation.document(raw.as_bytes().len());
        let row = Document::try_from(&raw).map_err(|_| CommandLedgerError::Corrupt)?;
        let entry = read_entry(&row).map_err(|_| CommandLedgerError::Corrupt)?;
        if !suffix_continues(expected.next(), Some(entry.seq)) {
            return Err(EvidenceError::Block(Reason::MissingEvidence));
        }
        fold.observe(&entry);
        budget.checkpoint().await;
    }
    observation.complete();
    if !suffix_continues(expected.next(), None) {
        return Err(EvidenceError::Block(Reason::MissingEvidence));
    }
    fold.finish()
}

// formal: no decision — Fold every entry of the complete scan, which reports a damaged log and does not quarantine it.
async fn read_whole<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    mut fold: Fold<'_>,
    session: &mut ClientSession,
) -> Result<CommandEvidence, EvidenceError> {
    complete_scan::complete(
        store,
        ScanCaller::CommandReconciliation,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::ReportOnly,
        },
        |entry| {
            fold.observe(&entry);
            Ok(())
        },
    )
    .await
    .map_err(|error| evidence_error(error, true))?;
    fold.finish()
}
