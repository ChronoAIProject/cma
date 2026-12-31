use super::*;
use cma_conversation_domain::agent_output_index::{
    stored_tool_matches, AgentOutputPosition, AgentOutputRecord,
};
use cma_conversation_domain::output_evidence::{
    inside_output_turn, matches_certified_turn, matches_output_capture, tool_point_valid,
    validate_indexed_change, OutputHead, TurnReferences,
};
use cma_conversation_domain::turn_points::{
    matches_prewrite_point, matches_turn_end, matches_turn_point, matches_usage_point,
    TurnEndPoint, UsagePoint,
};

pub(super) fn metadata(
    value: &AgentOutputMetadata,
    agent: &Agent,
    turn: Option<u64>,
) -> Result<(), AgentReadError> {
    let same_agent = value.agent_id == agent.id
        && value.created_at == agent.created_at
        && value.initial_model == agent.profile.content.model;
    let reader = OutputHead {
        through: value.through,
        runtime_generation: value.runtime_generation,
        active_turn: value.active_turn,
    };
    let captured = OutputHead {
        through: agent.conversation.last_seq,
        runtime_generation: agent.conversation.runtime_generation,
        active_turn: agent.conversation.active_turn,
    };
    let facts_turn = value.turn.as_ref().map(|t| t.facts.turn_sequence);
    let index_turn = value.index.as_ref().map(|i| i.turn_sequence);
    if !matches_output_capture(same_agent, reader, captured, facts_turn, index_turn, turn) {
        return Err(corrupt(
            "indexed output does not match its authorized capture",
        ));
    }
    if let (Some(turn), Some(index)) = (&value.turn, &value.index) {
        index
            .validate()
            .map_err(|_| corrupt("invalid output interval"))?;
        turn.facts
            .validate(index.through_sequence)
            .map_err(|_| corrupt("invalid turn interval"))?;
        let reader = TurnReferences {
            terminal: turn.terminal_sequence,
            usage: turn.usage_sequence,
            prewrite: turn.prewrite_sequence,
            legacy_model_known: turn.legacy_model_known,
        };
        let facts = TurnReferences {
            terminal: turn.facts.end_sequence,
            usage: turn.facts.response_usage_sequence,
            prewrite: turn.facts.prewrite_failure_sequence,
            legacy_model_known: turn.facts.legacy_model_known,
        };
        let same_agent = index.agent_id == value.agent_id;
        let (indexed, through) = (index.through_sequence, value.through);
        if !matches_certified_turn(same_agent, indexed, through, reader, facts) {
            return Err(corrupt("output facts disagree with the certified interval"));
        }
    }
    Ok(())
}

pub(super) fn tool(
    value: &AgentToolOutputState,
    call: &str,
    index: &crate::sandbox::agent_output_index::AgentTurnOutputIndex,
) -> Result<(), AgentReadError> {
    let position = AgentOutputPosition {
        turn_sequence: index.turn_sequence,
        through_sequence: index.through_sequence,
        changes: index.changes,
        totals: index.totals,
    };
    if !stored_tool_matches(position, call, value) {
        return Err(corrupt(
            "tool references leave their certified output interval",
        ));
    }
    Ok(())
}

pub(super) fn tool_points(
    tool: &AgentToolOutputState,
    rows: &[AgentLogEntry],
) -> Result<(), AgentReadError> {
    if rows.is_empty() {
        return Err(corrupt("tool start differs from its certified reference"));
    }
    for (offset, row) in rows.iter().enumerate() {
        let terminal = tool.terminal_sequence == Some(row.seq);
        tool_point_valid(offset == 0, terminal, &tool.call_id, row.output())
            .map_err(|refusal| AgentReadError::Corrupt(refusal.to_string()))?;
    }
    Ok(())
}

pub(super) fn change(
    value: &AgentOutputChange,
    index: &crate::sandbox::agent_output_index::AgentTurnOutputIndex,
) -> Result<(), AgentReadError> {
    value
        .before
        .validate(index.through_sequence)
        .map_err(|_| corrupt("invalid prior output counters"))?;
    value
        .after
        .validate(index.through_sequence)
        .map_err(|_| corrupt("invalid next output counters"))?;
    if !inside_output_turn(
        index.turn_sequence,
        index.through_sequence,
        value.source_sequence,
    ) {
        return Err(corrupt("output source leaves its turn interval"));
    }
    match (&value.tool, value.message_ordinal) {
        (None, Some(_)) if value.valid_message_change() => Ok(()),
        (Some(t), None) => {
            tool(t, &t.call_id, index)?;
            validate_indexed_change(
                t,
                value.source_sequence,
                value.item_ordinal,
                &value.before,
                &value.after,
            )
            .map_err(|refusal| AgentReadError::Corrupt(refusal.to_string()))
        }
        _ => Err(corrupt("output change has incompatible item references")),
    }
}

pub(super) fn point(
    metadata: &AgentOutputMetadata,
    row: &AgentLogEntry,
) -> Result<(), AgentReadError> {
    use crate::sandbox::{
        AgentLogKind, AgentOperationDelivery, AgentOperationKind, AgentTurnOutcome,
    };
    let Some(turn) = &metadata.turn else {
        return Ok(());
    };
    let facts = &turn.facts;
    let sequence = facts.turn_sequence;
    let (started, same_facts) = match &row.kind {
        AgentLogKind::TurnStarted {
            turn_sequence,
            model,
            origin_key,
        } => (
            Some(*turn_sequence),
            model == &facts.model
                && origin_key == &facts.origin_key
                && row.appended_at == facts.started_at,
        ),
        _ => (None, false),
    };
    if row.seq == sequence && !matches_turn_point(sequence, started, same_facts) {
        return Err(corrupt("turn start differs from its certified facts"));
    }
    let usage = match &row.kind {
        AgentLogKind::Usage {
            input_tokens,
            output_tokens,
            ..
        } => UsagePoint::Final {
            input: *input_tokens,
            output: *output_tokens,
        },
        AgentLogKind::UsageUpdated {
            turn_sequence,
            turn_input_tokens,
            turn_output_tokens,
            ..
        } => UsagePoint::Update {
            turn: *turn_sequence,
            input: *turn_input_tokens,
            output: *turn_output_tokens,
        },
        _ => UsagePoint::Other,
    };
    let certified = facts
        .response_usage
        .map(|v| (v.input_tokens, v.output_tokens));
    if turn.usage_sequence == Some(row.seq) && !matches_usage_point(sequence, usage, certified) {
        return Err(corrupt("usage source differs from its certified facts"));
    }
    let described = match &row.kind {
        AgentLogKind::TurnMetadataSet { turn_sequence, .. } => Some(*turn_sequence),
        _ => None,
    };
    if facts.metadata_sequence == Some(row.seq) && !matches_turn_point(sequence, described, true) {
        return Err(corrupt("metadata source belongs to another turn"));
    }
    let ended_at = match &facts.outcome {
        AgentTurnOutcome::Active => None,
        AgentTurnOutcome::Completed { at }
        | AgentTurnOutcome::Failed { at, .. }
        | AgentTurnOutcome::Interrupted { at } => Some(at),
    };
    let same_time = ended_at == Some(&row.appended_at);
    let end = match &row.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => TurnEndPoint::Completed {
            turn: *turn_sequence,
        },
        AgentLogKind::TurnFailed {
            turn_sequence,
            failure,
        } => TurnEndPoint::Failed {
            turn: *turn_sequence,
            certified: matches!(&facts.outcome,
                AgentTurnOutcome::Failed { failure: expected, .. } if failure == expected),
        },
        AgentLogKind::TurnInterrupted { turn_sequence } => TurnEndPoint::Interrupted {
            turn: *turn_sequence,
            certified: matches!(&facts.outcome, AgentTurnOutcome::Interrupted { .. }),
        },
        _ => TurnEndPoint::Other,
    };
    if turn.terminal_sequence == Some(row.seq)
        && !matches_turn_end(sequence, end, facts.source_completed, same_time)
    {
        return Err(corrupt("terminal source differs from its certified facts"));
    }
    let failed_operation = match &row.kind {
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence,
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::PreWriteFailed,
        } => Some(*operation_sequence),
        _ => None,
    };
    if turn.prewrite_sequence == Some(row.seq)
        && !matches_prewrite_point(sequence, failed_operation, same_time)
    {
        return Err(corrupt(
            "prewrite failure is not adjacent to its original terminal",
        ));
    }
    Ok(())
}
