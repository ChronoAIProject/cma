//! Read-only settlement inside the caller's existing transaction. No transaction
//! lifecycle, writes, reusable capture token or whole-history fallback.
use super::{
    collections::collection,
    corrupt,
    projection::{self, EvidenceRecord},
    read_format, read_head, Head, EVIDENCE,
};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentCommand, CertifiedCommandSource, CommandEvidence},
    Agent, AgentLogKind, AgentLogProjectionState, AgentLogTurnFacts,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

mod audit;
pub(in crate::store) use audit::read_for_audit;
mod points;
#[cfg(test)]
mod points_tests;

type Result<T> = std::result::Result<T, TransactionLogError>;

pub(in crate::store) enum ReadError {
    Read(TransactionLogError),
    Missing,
    Contradiction,
}

impl From<TransactionLogError> for ReadError {
    fn from(error: TransactionLogError) -> Self {
        Self::Read(error)
    }
}

pub(in crate::store) async fn read_transaction(
    store: &MongoSandboxStore,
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

pub(in crate::store) struct EvidenceSource {
    head: Head,
    state: AgentLogProjectionState,
    live: bool,
    runtime_generation: Option<u64>,
}

/// The audit reuses this proof only inside its read-only snapshot transaction.
pub(in crate::store) async fn read_source(
    store: &MongoSandboxStore,
    agent: &Agent,
    agent_row: &Document,
    session: &mut ClientSession,
) -> Result<Option<EvidenceSource>> {
    if crate::store::agents::read_agent(agent_row)? != *agent {
        return Err(corrupt().into());
    }
    if read_format(agent_row)?.is_none() {
        return Ok(None);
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

    fn certify(
        &self,
        source: &EvidenceSource,
        command: &AdmittedAgentCommand,
        rows: &std::collections::BTreeMap<u64, layer2_core::sandbox::AgentLogEntry>,
    ) -> std::result::Result<CommandEvidence, ReadError> {
        let point = |sequence: u64| rows.get(&sequence).ok_or(ReadError::Missing);
        let optional = |sequence: Option<u64>| sequence.map(point).transpose();
        let pending_row = optional(self.pending.as_ref().map(|(_, seq)| *seq))?;
        if self.pending.as_ref().zip(pending_row).is_some_and(|((key, _), row)|
            !matches!(&row.kind, AgentLogKind::ApprovalRequested { approval_id, .. } if approval_id == key)) {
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

async fn read_certified(
    store: &MongoSandboxStore,
    source: &EvidenceSource,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> std::result::Result<CommandEvidence, ReadError> {
    let plan = plan(store, source, command, session).await?;
    let rows = points::read(store, &source.head, plan.requested(), session).await?;
    plan.certify(source, command, &rows)
}

async fn plan(
    store: &MongoSandboxStore,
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
    if dispatch.claim.agent_id.as_str() != head.agent_id {
        return Err(ReadError::Contradiction);
    }
    let turn = dispatch.turn_sequence;
    let Some(EvidenceRecord::Turn { facts }) =
        projection::evidence(store, head, "turn", &turn.to_string(), session).await?
    else {
        return Err(ReadError::Missing);
    };
    if facts.turn_sequence != turn
        || state
            .active
            .as_ref()
            .into_iter()
            .chain(state.latest_completed.as_ref())
            .any(|current| current.turn_sequence == turn && current != facts.as_ref())
        || (facts.end_sequence.is_none() && state.active.as_ref() != Some(facts.as_ref()))
    {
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
    if operation_sequence != dispatch.operation_sequence {
        return Err(ReadError::Contradiction);
    }
    let is_message = matches!(
        command.receipt.envelope.command,
        AgentCommand::Message { .. }
    );
    let prewrite = is_message
        .then_some(facts.prewrite_failure_sequence)
        .flatten();
    let mut approval_close = None;
    let pending = if is_message && facts.end_sequence.is_none() {
        // The epoch's range is indexed. One member proves nonemptiness without
        // collecting the approval set or scanning lifetime resolved approvals.
        if state.approval_epoch == turn {
            pending_approval(store, head, turn, session).await?
        } else if state.approval_epoch > turn
            && (!source.live || source.runtime_generation != Some(dispatch.runtime_generation))
        {
            approval_close = Some(state.approval_epoch);
            None
        } else {
            return Err(ReadError::Contradiction);
        }
    } else {
        None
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

async fn pending_approval(
    store: &MongoSandboxStore,
    head: &Head,
    turn: u64,
    session: &mut ClientSession,
) -> Result<Option<(String, u64)>> {
    let evidence = collection(store, EVIDENCE);
    let query = evidence
        .find_one(doc! {
            "agent_id": &head.agent_id, "incarnation": &head.incarnation,
            "evidence_generation": &head.evidence_generation, "kind": "approval",
            "record.epoch": turn as i64, "record.request_sequence": {"$gt": 0_i64},
        })
        .sort(doc! {"record.request_sequence":1,"entity_key":1})
        .session(&mut *session);
    let Some(row) = measure_evidence_read(EvidenceRead::SegmentedPoint, query)
        .await
        .map_err(TransactionLogError::Driver)?
    else {
        return Ok(None);
    };
    let key = row.get_str("entity_key").map_err(|_| corrupt())?.to_owned();
    let EvidenceRecord::Approval {
        approval_id,
        request_sequence: Some(sequence),
        turn_sequence,
        epoch: actual,
    } = projection::read_evidence(head, "approval", &key, row)?
    else {
        return Err(corrupt().into());
    };
    if actual != turn || turn_sequence != Some(turn) || approval_id != key {
        return Err(corrupt().into());
    }
    Ok(Some((key, sequence)))
}
