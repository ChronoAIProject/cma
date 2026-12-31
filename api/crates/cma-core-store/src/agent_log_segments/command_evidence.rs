//! Read-only settlement inside the caller's existing transaction. No transaction
//! lifecycle, writes, reusable capture token or whole-history fallback.
use super::{
    corrupt,
    event_views::requested_approval,
    evidence::{read_evidence, EvidenceRecord},
    projection::stored as projection,
    read_format,
    read_observation::ReadPort,
    reads::certified::read_head,
    Head, TransactionLogError,
};
use crate::agent_log_segments::log_store::AgentLogs;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentCommand, CertifiedCommandSource, CommandEvidence},
    Agent, AgentLogProjectionState, AgentLogTurnFacts,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

mod audit;
pub use audit::read_for_audit;
pub mod points;
#[doc(hidden)]
pub mod rules;
use rules::{
    approval_request, approval_row_proves, approval_scope, dispatch_linked, prewrite_point,
    source_read, turn_current, ApprovalFact, ApprovalScope, ApprovalState, DispatchLink,
    SourceFormat, SourceRead, TurnRecord,
};

type Result<T> = std::result::Result<T, TransactionLogError>;

pub enum ReadError {
    Read(TransactionLogError),
    Missing,
    Contradiction,
}

impl From<TransactionLogError> for ReadError {
    // formal: no decision — Keep the original read failure.
    fn from(error: TransactionLogError) -> Self {
        Self::Read(error)
    }
}

// formal: core — Settle one command from certified evidence in the caller's transaction. | MongoDB driver | Return nothing for a log in the older form, and use one source for all reads. | agent_log_segments::command_evidence::rules::source_read
pub async fn read_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    agent_row: &Document,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> std::result::Result<Option<CommandEvidence>, ReadError> {
    let Some(source) = read_source(store, agent, agent_row, session).await? else {
        return Ok(None);
    };
    read_certified(store, &source, command, session)
        .await
        .map(Some)
}

pub struct EvidenceSource {
    head: Head,
    state: AgentLogProjectionState,
    live: bool,
    runtime_generation: Option<u64>,
}

/// The audit reuses this proof only inside its read-only snapshot transaction.
// formal: core — Certify the exact Agent row, its head and its projection. | MongoDB driver and BSON | Refuse a different Agent before reading the format, then read the head and the projection on the same session. | agent_log_segments::command_evidence::rules::source_read
pub async fn read_source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    agent_row: &Document,
    session: &mut ClientSession,
) -> Result<Option<EvidenceSource>> {
    let stored = P::read_agent(agent_row)?;
    let format = || {
        read_format(agent_row).map(|format| match format {
            None => SourceFormat::Legacy,
            Some(_) => SourceFormat::Segmented,
        })
    };
    match source_read(&stored, agent, <Agent as PartialEq>::eq, format)? {
        SourceRead::Refused => return Err(corrupt().into()),
        SourceRead::Legacy => return Ok(None),
        SourceRead::Certified => {}
    }
    let head = read_head(store, agent_row, session, false).await?;
    let state = projection::read(store, agent, &head, session).await?;
    Ok(Some(EvidenceSource {
        head,
        state,
        live: agent.status.is_live(),
        runtime_generation: agent.conversation.runtime_generation,
    }))
}

struct EvidencePlan {
    facts: Box<AgentLogTurnFacts>,
    operation_sequence: u64,
    delivery_sequence: u64,
    prewrite: Option<u64>,
    pending: Option<(String, u64)>,
    approval_close: Option<u64>,
}

impl EvidencePlan {
    // formal: no decision — Name the eight points of this plan in their original order.
    fn requested(&self) -> [Option<u64>; 8] {
        [
            Some(self.facts.turn_sequence),
            Some(self.operation_sequence),
            Some(self.delivery_sequence),
            self.facts.end_sequence,
            self.prewrite,
            self.facts.approval_change_sequence,
            self.pending.as_ref().map(|(_, seq)| *seq),
            self.approval_close,
        ]
    }

    // formal: core — Join the planned facts with their original rows. | layer2_core command evidence | Require every planned row, and the exact request of a pending approval, before the original qualification. | agent_log_segments::command_evidence::rules::approval_row_proves
    fn certify(
        &self,
        source: &EvidenceSource,
        command: &AdmittedAgentCommand,
        rows: &std::collections::BTreeMap<u64, layer2_core::sandbox::AgentLogEntry>,
    ) -> std::result::Result<CommandEvidence, ReadError> {
        let point = |sequence: u64| rows.get(&sequence).ok_or(ReadError::Missing);
        let optional = |sequence: Option<u64>| sequence.map(point).transpose();
        let pending_row = optional(self.pending.as_ref().map(|(_, seq)| *seq))?;
        let requested = pending_row.and_then(|row| requested_approval(&row.kind));
        let pending = self.pending.as_ref().map(|(key, _)| key.as_str());
        if !approval_row_proves(pending, requested) {
            return Err(ReadError::Contradiction);
        }
        CommandEvidence::from_certified_source(
            command,
            CertifiedCommandSource {
                through: source.state.through_seq,
                facts: &self.facts,
                start: point(self.facts.turn_sequence)?,
                fence: point(self.operation_sequence)?,
                delivery: point(self.delivery_sequence)?,
                terminal: optional(self.facts.end_sequence)?,
                prewrite: optional(self.prewrite)?,
                last_approval: optional(self.facts.approval_change_sequence)?,
                pending_approval: pending_row,
                approval_scope_closed_at: optional(self.approval_close)?,
            },
        )
        .map_err(|_| ReadError::Contradiction)
    }
}

// formal: core — Plan one command and prove its points on the same session. | MongoDB driver | Read the planned original rows once and qualify them. | agent_log_segments::command_evidence::rules::approval_row_proves
async fn read_certified<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &EvidenceSource,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> std::result::Result<CommandEvidence, ReadError> {
    let plan = plan(store, source, command, session).await?;
    let rows = points::read(store, &source.head, plan.requested(), session).await?;
    plan.certify(source, command, &rows)
}

// formal: core — Select the facts that settle one command. | MongoDB driver and layer2_core projection | Follow the dispatch to its turn and operation, then resolve the approval scope of an open message. | agent_log_segments::command_evidence::rules::turn_current
async fn plan<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &EvidenceSource,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> std::result::Result<EvidencePlan, ReadError> {
    let EvidenceSource { head, state, .. } = source;
    let dispatch = command
        .work
        .dispatch
        .as_ref()
        .ok_or(ReadError::Contradiction)?;
    if !dispatch_linked(DispatchLink::Agent(
        dispatch.claim.agent_id.as_str(),
        &head.agent_id,
    )) {
        return Err(ReadError::Contradiction);
    }
    let turn = dispatch.turn_sequence;
    let Some(EvidenceRecord::Turn { facts }) =
        projection::evidence(store, head, "turn", &turn.to_string(), session).await?
    else {
        return Err(ReadError::Missing);
    };
    if !turn_current(
        turn,
        turn_record(&facts),
        facts.end_sequence.is_some(),
        state.active.as_ref().map(turn_record),
        state.latest_completed.as_ref().map(turn_record),
        <AgentLogTurnFacts as PartialEq>::eq,
    ) {
        return Err(ReadError::Contradiction);
    }
    let Some(EvidenceRecord::Operation {
        operation_sequence,
        sequence,
    }) = projection::evidence(
        store,
        head,
        "operation",
        &dispatch.operation_sequence.to_string(),
        session,
    )
    .await?
    else {
        return Err(ReadError::Missing);
    };
    if !dispatch_linked(DispatchLink::Operation(
        dispatch.operation_sequence,
        operation_sequence,
    )) {
        return Err(ReadError::Contradiction);
    }
    let is_message = matches!(
        command.receipt.envelope.command,
        AgentCommand::Message { .. }
    );
    let prewrite = prewrite_point(is_message, facts.prewrite_failure_sequence);
    let scope = approval_scope(
        is_message,
        facts.end_sequence,
        turn,
        dispatch.runtime_generation,
        ApprovalState {
            epoch: state.approval_epoch,
            live: source.live,
            runtime: source.runtime_generation,
        },
    );
    let (pending, approval_close) = match scope {
        ApprovalScope::Unneeded => (None, None),
        // The epoch's range is indexed. One member proves nonemptiness without
        // collecting the approval set or scanning lifetime resolved approvals.
        ApprovalScope::Pending => (pending_approval(store, head, turn, session).await?, None),
        ApprovalScope::Closed(sequence) => (None, Some(sequence)),
        ApprovalScope::Contradiction => return Err(ReadError::Contradiction),
    };
    Ok(EvidencePlan {
        facts,
        operation_sequence,
        delivery_sequence: sequence,
        prewrite,
        pending,
        approval_close,
    })
}

// formal: no decision — Name the turn of these facts.
fn turn_record(facts: &AgentLogTurnFacts) -> TurnRecord<'_, AgentLogTurnFacts> {
    TurnRecord {
        turn: facts.turn_sequence,
        facts,
    }
}

// formal: core — Read the first pending approval of this turn's epoch. | MongoDB driver and BSON | Query the exact generation and epoch in the original order and validate the returned fact. | agent_log_segments::command_evidence::rules::approval_request
async fn pending_approval<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    turn: u64,
    session: &mut ClientSession,
) -> Result<Option<(String, u64)>> {
    let query = store
        .segments
        .evidence
        .find_one(doc! {
            "agent_id": &head.agent_id, "incarnation": &head.incarnation,
            "evidence_generation": &head.evidence_generation, "kind": "approval",
            "record.epoch": turn as i64, "record.request_sequence": {"$gt": 0_i64},
        })
        .sort(doc! {"record.request_sequence":1,"entity_key":1})
        .session(&mut *session);
    let Some(row) = P::measure_segmented_point(query)
        .await
        .map_err(TransactionLogError::Driver)?
    else {
        return Ok(None);
    };
    let key = row.get_str("entity_key").map_err(|_| corrupt())?.to_owned();
    let EvidenceRecord::Approval {
        approval_id,
        request_sequence,
        turn_sequence,
        epoch,
    } = read_evidence(head, "approval", &key, row)?
    else {
        return Err(corrupt().into());
    };
    let fact = ApprovalFact {
        id: &approval_id,
        request: request_sequence,
        turn: turn_sequence,
        epoch,
    };
    let sequence = approval_request(turn, &key, fact).ok_or_else(corrupt)?;
    Ok(Some((key, sequence)))
}
