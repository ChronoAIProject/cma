use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentCommand, CommandDispatch, CommandEvidence},
    AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
};

use crate::store::agent_log::read_entry;
use crate::store::agent_log_integrity::{
    scan_complete_log_with_policy, trusted_summary, IntegrityFailurePolicy, TransactionLogError,
};
use crate::store::agent_log_telemetry::ScanCaller;
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::doc, ClientSession};

use super::{evidence_error, EvidenceError, MongoSandboxStore, Reason};

pub(super) struct Fold<'a> {
    dispatch: &'a CommandDispatch,
    operation: AgentOperationKind,
    message_origin: Option<String>,
    evidence: CommandEvidence,
    contradiction: Option<u64>,
    unusable: bool,
}

impl<'a> Fold<'a> {
    pub(super) fn new(
        command: &AdmittedAgentCommand,
        dispatch: &'a CommandDispatch,
        bounded: bool,
    ) -> Result<Self, EvidenceError> {
        let envelope = &command.receipt.envelope;
        Ok(Self {
            dispatch,
            operation: envelope.command.kind(),
            message_origin: matches!(envelope.command, AgentCommand::Message { .. })
                .then(|| format!("command:{}", envelope.command_id)),
            evidence: if bounded {
                CommandEvidence::from_trusted_message_prefix(command)?
            } else {
                CommandEvidence::new(command)?
            },
            contradiction: None,
            unusable: false,
        })
    }

    /// Both readers finish validating the sequence interval before using the
    /// result. Only an intrinsically contradictory point supports a row fence.
    pub(super) fn observe(&mut self, entry: &AgentLogEntry) {
        if self.contradiction.is_some() {
            return;
        }
        let wrong_dispatch = entry.seq == self.dispatch.operation_sequence
            && (entry.appended_at != self.dispatch.fenced_at
                || entry.kind
                    != (AgentLogKind::OperationDeliveryChanged {
                        operation_sequence: entry.seq,
                        operation: self.operation,
                        state: AgentOperationDelivery::DispatchFenced,
                    }));
        let wrong_turn = entry.seq == self.dispatch.turn_sequence
            && self.message_origin.as_ref().is_some_and(|origin| {
                !matches!(&entry.kind,
                    AgentLogKind::TurnStarted { turn_sequence, origin_key, .. }
                    if *turn_sequence == entry.seq && origin_key.as_ref() == Some(origin))
            });
        if wrong_dispatch || wrong_turn {
            self.contradiction = Some(entry.seq);
        } else if !self.unusable {
            self.unusable = self.evidence.observe(entry).is_err();
        }
    }

    pub(super) fn finish(self) -> Result<CommandEvidence, EvidenceError> {
        if let Some(sequence) = self.contradiction {
            Err(EvidenceError::LegacyContradiction(sequence))
        } else if self.unusable {
            Err(EvidenceError::Block(Reason::EvidenceRead))
        } else {
            Ok(self.evidence)
        }
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    agent_row: &mongodb::bson::Document,
    command: &AdmittedAgentCommand,
    publication: Option<&super::ConversationReceipt>,
    session: &mut ClientSession,
) -> Result<CommandEvidence, EvidenceError> {
    let agent_id = &agent.id;
    let dispatch = command
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    // The fresh legacy publication has already proved its prefix in this transaction.
    // A longer response still needs only the suffix after that same proven prefix.
    let published =
        publication.is_some_and(|receipt| receipt.segmented.is_none() && &receipt.agent == agent);
    let bounded = matches!(
        command.receipt.envelope.command,
        layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
    ) && !command.receipt.envelope.is_first_message()
        && dispatch.operation_sequence.checked_add(1) == Some(dispatch.turn_sequence)
        && dispatch.operation_sequence <= agent.conversation.last_seq
        && (published
            || trusted_summary(
                store.logs(),
                agent,
                agent_row,
                ScanCaller::CommandReconciliation,
                session,
                false,
            )
            .await
            .map_err(evidence_error)?
            .is_some());
    let mut fold = Fold::new(command, dispatch, bounded)?;
    if bounded {
        use crate::store::{
            cooperative_budget::CooperativeBudget, execution_sections::MonotonicClock,
        };
        use futures_util::TryStreamExt;
        let mut observation =
            crate::store::mongo_read_telemetry::Read::find(store.agent_log.name());
        let collection = store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>();
        let mut rows = collection
            .find(doc! { "agent_id": agent_id.as_str(),
            "seq": { "$gte": dispatch.operation_sequence as i64 } })
            .sort(doc! { "seq": 1 })
            .batch_size(cma_core_store::agent_log_storage::scan_options::COMPLETE_SCAN_BATCH)
            .session(&mut *session)
            .await?;
        let mut expected = dispatch.operation_sequence..=agent.conversation.last_seq;
        let mut budget = CooperativeBudget::new(store.scan_cooperation, MonotonicClock);
        while let Some(raw) = rows.stream(&mut *session).try_next().await? {
            observation.document(raw.as_bytes().len());
            let row =
                mongodb::bson::Document::try_from(&raw).map_err(|_| CommandLedgerError::Corrupt)?;
            let entry = read_entry(&row).map_err(|_| EvidenceError::Block(Reason::EvidenceRead))?;
            if expected.next() != Some(entry.seq) {
                return Err(EvidenceError::Block(Reason::MissingEvidence));
            }
            fold.observe(&entry);
            budget.checkpoint().await;
        }
        observation.complete();
        if expected.next().is_some() {
            return Err(EvidenceError::Block(Reason::MissingEvidence));
        }
    } else {
        scan_complete_log_with_policy(
            ScanCaller::CommandReconciliation,
            store,
            agent_id,
            agent.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            |entry| {
                fold.observe(&entry);
                Ok(())
            },
        )
        .await
        .map_err(|error| match error {
            // The scan checked supported rows against a fixed snapshot head.
            // A gap here is incomplete history, unlike a concurrent CAS loss.
            TransactionLogError::Domain(SandboxStoreError::SequenceConflict) => {
                EvidenceError::Block(Reason::MissingEvidence)
            }
            error => evidence_error(error),
        })?;
    }
    fold.finish()
}
