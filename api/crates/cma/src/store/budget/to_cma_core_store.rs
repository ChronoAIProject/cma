//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TurnRecord {
    pub(super) owner: layer2_core::SubjectId,
    pub(super) agent_id: layer2_core::AgentId,
    pub(super) turn_sequence: Option<u64>,
    pub(super) runtime_generation: Option<u64>,
    pub(super) reservation: TurnReservation,
    /// The platform period this liability was charged to; absent for
    /// reservations made before a platform policy was enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) period_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) period_shard: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) certification: Option<certification::Certification>,
}

pub(super) fn domain(reason: BudgetError) -> ApplyError {
    ApplyError::Domain(layer2_core::sandbox::store::SandboxStoreError::Budget(
        reason,
    ))
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(document: &Document) -> Result<T, ApplyError> {
    if document
        .get_document("record")
        .is_ok_and(certification::present)
    {
        return Err(domain(BudgetError::Unavailable));
    }
    super::super::sandbox_mongo::read_record(document).map_err(|_| domain(BudgetError::Unavailable))
}

pub(in super::super) fn turn_key(agent: &Agent, turn: u64) -> String {
    format!("turn:{}:{turn}", agent.id.as_str())
}

pub(in super::super) fn validate_stale_turn_reservation(
    row: &Document,
    agent: &Agent,
    turn: u64,
    settled: bool,
) -> Result<(), ApplyError> {
    let record: TurnRecord = decode(row)?;
    if record.agent_id != agent.id
        || record.owner != agent.owner
        || record.turn_sequence != Some(turn)
        || record.runtime_generation != agent.conversation.runtime_generation
    {
        return Err(domain(BudgetError::Unavailable));
    }
    if record.reservation.settled != settled || (!settled && record.reservation.stop.is_some()) {
        return Err(ApplyError::Domain(
            layer2_core::sandbox::store::SandboxStoreError::Conflict,
        ));
    }
    Ok(())
}
