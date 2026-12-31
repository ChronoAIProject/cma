//! Settlement from authenticated sparse source points and complete indexed facts.
use super::*;
use crate::sandbox::{AgentLogTurnFacts, AgentTurnOutcome};
use cma_conversation_domain::certified_approvals::{
    approval_wait, refutes_open_approval, ApprovalWait, LastApproval,
};
use cma_conversation_domain::command_evidence::{
    closes_approvals, matches_certified_end, matches_command_rows, valid_certified_row,
    valid_pending_approval, valid_prewrite_end, CertifiedOutcome, CommandRows, IndexedTurn,
};
use cma_conversation_domain::turn_points::TurnEndPoint;

/// Internal persistence input, never client authority. The store must certify
/// the current head, complete turn/operation indexes and pending-approval query
/// in the same transaction, and authenticate every original source point.
pub struct CertifiedCommandSource<'a> {
    pub through: u64,
    pub facts: &'a AgentLogTurnFacts,
    pub start: &'a AgentLogEntry,
    pub fence: &'a AgentLogEntry,
    pub delivery: &'a AgentLogEntry,
    pub terminal: Option<&'a AgentLogEntry>,
    pub prewrite: Option<&'a AgentLogEntry>,
    pub last_approval: Option<&'a AgentLogEntry>,
    /// One authenticated member proves nonemptiness; None certifies absence.
    /// This is not a list of all approvals and cannot seed a subsequent fold.
    pub pending_approval: Option<&'a AgentLogEntry>,
    /// Original lifecycle event at the current projection's approval epoch.
    pub approval_scope_closed_at: Option<&'a AgentLogEntry>,
}

impl CommandEvidence {
    /// Build a one-shot settlement fold without reading unrelated message text.
    /// Contiguous `observe` is unchanged; this separate entry point relies on
    /// the store's complete publication indexes to certify omitted events.
    pub fn from_certified_source(
        command: &AdmittedAgentCommand,
        source: CertifiedCommandSource<'_>,
    ) -> Result<Self, CommandLedgerError> {
        let mut evidence = Self::new(command)?;
        let dispatch = &evidence.dispatch;
        let facts = source.facts;
        facts
            .validate(source.through)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let sequence = |row: &AgentLogEntry| row.seq;
        let positions = CommandRows {
            message: evidence.message,
            start: source.start.seq,
            fence: source.fence.seq,
            delivery: source.delivery.seq,
            terminal: source.terminal.map(sequence),
            prewrite: source.prewrite.map(sequence),
            approval: source.last_approval.map(sequence),
        };
        let indexed = IndexedTurn {
            turn: facts.turn_sequence,
            end: facts.end_sequence,
            prewrite: facts.prewrite_failure_sequence,
            approval: facts.approval_change_sequence,
        };
        if facts.turn_sequence != dispatch.turn_sequence
            || facts.runtime_generation != dispatch.runtime_generation
            || !matches_command_rows(positions, dispatch.operation_sequence, indexed)
            || source.start.appended_at != facts.started_at
            || !matches!(&source.start.kind, AgentLogKind::TurnStarted { turn_sequence, origin_key, model }
                if *turn_sequence == facts.turn_sequence && origin_key == &facts.origin_key && model == &facts.model)
            || !matches!(&source.delivery.kind, AgentLogKind::OperationDeliveryChanged { operation_sequence, operation, .. }
                if *operation_sequence == dispatch.operation_sequence && *operation == evidence.kind)
        {
            return Err(CommandLedgerError::Corrupt);
        }
        validate_terminal(facts, source.terminal)?;
        if let Some(close) = source.approval_scope_closed_at {
            let ended = matches!(
                close.kind,
                AgentLogKind::Stopped { .. } | AgentLogKind::Deleted
            );
            let pending = source.pending_approval.is_some();
            if !closes_approvals(ended, pending, positions, close.seq) {
                return Err(CommandLedgerError::Corrupt);
            }
            // Only the ordinary lost-runtime branch may settle an otherwise
            // nonterminal message using this lifecycle boundary.
            evidence.closed_approval_scope = true;
        }
        if source.prewrite.is_some_and(|row| {
            let is_delivery = row == source.delivery
                && row.kind
                    == (AgentLogKind::OperationDeliveryChanged {
                        operation_sequence: dispatch.operation_sequence,
                        operation: evidence.kind,
                        state: AgentOperationDelivery::PreWriteFailed,
                    });
            let same_time = source
                .terminal
                .is_some_and(|end| row.appended_at == end.appended_at);
            !valid_prewrite_end(row.seq, positions.terminal, is_delivery, same_time)
        }) || source.last_approval.is_some_and(|row| {
            !matches!(
                row.kind,
                AgentLogKind::ApprovalRequested { .. } | AgentLogKind::ApprovalResolved { .. }
            )
        }) || source.pending_approval.is_some_and(|row| {
            let requested = matches!(row.kind, AgentLogKind::ApprovalRequested { .. });
            !valid_pending_approval(indexed, requested, row.seq)
        }) {
            return Err(CommandLedgerError::Corrupt);
        }

        if let Some(AgentLogEntry {
            kind: AgentLogKind::ApprovalRequested { approval_id, .. },
            seq,
            ..
        }) = source.pending_approval
        {
            let last = source.last_approval.and_then(|last| {
                let (requested, id) = match &last.kind {
                    AgentLogKind::ApprovalRequested { approval_id, .. } => (true, approval_id),
                    AgentLogKind::ApprovalResolved { approval_id, .. } => (false, approval_id),
                    _ => return None,
                };
                Some(LastApproval {
                    sequence: last.seq,
                    requested,
                    same_approval: id == approval_id,
                })
            });
            if refutes_open_approval(*seq, last) {
                return Err(CommandLedgerError::Corrupt);
            }
        }

        let mut rows = vec![source.start, source.fence, source.delivery];
        rows.extend(source.terminal);
        rows.extend(source.prewrite);
        rows.extend(source.last_approval);
        rows.extend(source.pending_approval);
        rows.extend(source.approval_scope_closed_at);
        rows.sort_unstable_by_key(|row| row.seq);
        if rows.iter().any(|row| {
            let same_agent = row.agent_id == dispatch.claim.agent_id;
            let dated = seconds_from_rfc3339(&row.appended_at).is_some();
            !valid_certified_row(row.seq, source.through, same_agent, dated)
        }) || rows
            .windows(2)
            .any(|pair| pair[0].seq == pair[1].seq && pair[0] != pair[1])
        {
            return Err(CommandLedgerError::Corrupt);
        }
        rows.dedup_by_key(|row| row.seq);
        for row in rows {
            // The authenticated indexes certify that omitted rows cannot change
            // this command's delivery/terminal facts. Keep original sequences
            // so adjacency and source-deferred checks remain exact.
            evidence.cursor = row.seq - 1;
            evidence.observe(row)?;
        }
        if !evidence.fence_seen || !evidence.turn_seen {
            return Err(CommandLedgerError::Corrupt);
        }
        if evidence.message && !evidence.status.is_terminal() {
            evidence.approvals.clear();
            let open = match source.pending_approval.map(|row| &row.kind) {
                Some(AgentLogKind::ApprovalRequested { approval_id, .. }) => Some(approval_id),
                _ => None,
            };
            let last_requested = source
                .last_approval
                .is_some_and(|row| matches!(row.kind, AgentLogKind::ApprovalRequested { .. }));
            match approval_wait(
                open.is_some(),
                evidence.closed_approval_scope,
                last_requested,
            ) {
                ApprovalWait::Waits => {
                    evidence.approvals.extend(open.cloned());
                    evidence.status = AgentResponseStatus::WaitingAction;
                }
                ApprovalWait::Clear => {}
                ApprovalWait::Refuse => return Err(CommandLedgerError::Corrupt),
            }
        }
        evidence.cursor = source.through;
        evidence.sealed = true;
        Ok(evidence)
    }
}

fn validate_terminal(
    facts: &AgentLogTurnFacts,
    terminal: Option<&AgentLogEntry>,
) -> Result<(), CommandLedgerError> {
    let (outcome, ended_at) = match &facts.outcome {
        AgentTurnOutcome::Active => (CertifiedOutcome::Active, None),
        AgentTurnOutcome::Completed { at } => (CertifiedOutcome::Completed, Some(at)),
        AgentTurnOutcome::Interrupted { at } => (CertifiedOutcome::Interrupted, Some(at)),
        AgentTurnOutcome::Failed { at, .. } => (CertifiedOutcome::Failed, Some(at)),
    };
    let end = terminal.map(|row| match &row.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => TurnEndPoint::Completed {
            turn: *turn_sequence,
        },
        AgentLogKind::TurnInterrupted { turn_sequence } => TurnEndPoint::Interrupted {
            turn: *turn_sequence,
            certified: outcome == CertifiedOutcome::Interrupted,
        },
        AgentLogKind::TurnFailed {
            turn_sequence,
            failure,
        } => TurnEndPoint::Failed {
            turn: *turn_sequence,
            certified: matches!(&facts.outcome,
                AgentTurnOutcome::Failed { failure: expected, .. } if failure == expected),
        },
        _ => TurnEndPoint::Other,
    });
    // Response projection marks lost output as failed; command settlement
    // retains the original durable terminal, just like the contiguous fold.
    if matches_certified_end(
        facts.turn_sequence,
        end,
        outcome,
        facts.source_completed,
        facts.lost_frames,
        terminal.map(|row| &row.appended_at) == ended_at,
    ) {
        Ok(())
    } else {
        Err(CommandLedgerError::Corrupt)
    }
}
