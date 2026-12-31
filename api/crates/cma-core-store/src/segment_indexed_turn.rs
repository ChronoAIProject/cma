//! Load and verify the certified evidence for one indexed response turn.

use std::future::Future;

use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_output_index::AgentTurnOutputIndex,
        store::{indexed::AgentOutputTurn, SandboxStoreError},
        AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
    },
};

mod facts;
pub mod rules;

use rules::{
    point_request, source_matches, turn_in_snapshot, turn_index_matches, validate_turn_evidence,
    FollowingPoint, TurnStart,
};

pub trait TurnRead {
    fn read_facts(
        &mut self,
        turn: u64,
    ) -> impl Future<Output = Result<Box<AgentLogTurnFacts>, SandboxStoreError>> + Send;

    fn read_index(
        &mut self,
        turn: u64,
    ) -> impl Future<Output = Result<AgentTurnOutputIndex, SandboxStoreError>> + Send;

    fn read_source(
        &mut self,
        points: &[u64],
    ) -> impl Future<Output = Result<Vec<AgentLogEntry>, SandboxStoreError>> + Send;
}

// formal: open — The retained turn facts validator still needs its domain contract. | segment_indexed_turn::rules::turn_in_snapshot | segment_indexed_turn::rules::turn_index_matches | segment_indexed_turn::rules::validate_turn_evidence | segment_indexed_turn::rules::point_request | segment_indexed_turn::rules::source_matches
pub async fn load_turn(
    read: &mut impl TurnRead,
    agent_id: &AgentId,
    through: u64,
    turn: u64,
    corrupt: fn() -> SandboxStoreError,
) -> Result<(AgentOutputTurn, AgentTurnOutputIndex), SandboxStoreError> {
    if !turn_in_snapshot(turn, through) {
        return Err(SandboxStoreError::NotFound);
    }
    let facts = read.read_facts(turn).await?;
    let index = read.read_index(turn).await?;
    if !turn_index_matches(
        agent_id.as_str(),
        index.agent_id.as_str(),
        turn,
        index.turn_sequence,
        facts.turn_sequence,
        index.through_sequence,
        through,
        facts.end_sequence,
    ) {
        return Err(corrupt());
    }
    validate_turn_evidence(
        &index,
        facts.as_ref(),
        AgentTurnOutputIndex::validate,
        |index, facts| facts.validate(index.through_sequence),
    )
    .map_err(|_| corrupt())?;

    let planned = point_request(turn, index.through_sequence, through);
    let mut points = vec![planned.start];
    points.extend(planned.successor);
    let rows = read.read_source(&points).await?;
    let expected = TurnStart {
        turn,
        origin_key: facts.origin_key.as_deref(),
        model: facts.model.as_deref(),
        appended_at: &facts.started_at,
    };
    let row = &rows[0];
    let first = match &row.kind {
        AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            model,
        } => Some(TurnStart {
            turn: *turn_sequence,
            origin_key: origin_key.as_deref(),
            model: model.as_deref(),
            appended_at: &row.appended_at,
        }),
        _ => None,
    };
    let following = match rows.get(1) {
        None => FollowingPoint::Absent,
        Some(row) => match row.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => FollowingPoint::Turn {
                row: row.seq,
                turn: turn_sequence,
            },
            _ => FollowingPoint::Other,
        },
    };
    if !source_matches(expected, first, following) {
        return Err(corrupt());
    }
    Ok((facts::convert(*facts, corrupt)?, index))
}
