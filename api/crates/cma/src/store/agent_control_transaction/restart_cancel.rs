//! Persisted marker retained for historical Restart teardown readback.

use super::{ApplyError, ControlSnapshot};
use crate::store::agent_control_receipt::RESTART_PREDECESSOR_FIELD;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentControlStoreError, AgentRestartAcceptance},
    Agent, AgentStatus, AgentStopReason,
};

pub(in crate::store) const TEARDOWN: &str = "control_restart_teardown_v1";

/// Delete retains the verified closure that preceded an unfinished Restart.
pub(super) fn preserve_closed_stop(
    current: &ControlSnapshot,
    previous: Option<&ActiveOpLease>,
    next: &mut Agent,
) -> Result<(), ApplyError> {
    if current.agent.status != AgentStatus::Restarting || next.status != AgentStatus::Deleting {
        return Ok(());
    }
    let conflict = || ApplyError::Domain(AgentControlStoreError::Conflict);
    let lease = previous.ok_or_else(conflict)?;
    let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_document(
        current
            .row
            .get_document(super::restart::ACTIVE_RESTART_FIELD)
            .map_err(|_| conflict())?
            .clone(),
    )
    .map_err(|_| conflict())?;
    let source =
        super::restart::qualified_restart_source(&current.row, &current.agent, lease, &acceptance)
            .ok_or_else(conflict)?;
    let predecessor = current
        .row
        .get_document(RESTART_PREDECESSOR_FIELD)
        .map_err(|_| conflict())?;
    let stopped_at = predecessor.get_str("stopped_at").map_err(|_| conflict())?;
    if stopped_at != source.stop.completed_at.as_str() {
        return Err(conflict());
    }
    next.stopped_at = Some(stopped_at.to_owned());
    next.stop_reason = Some(AgentStopReason::Owner);
    Ok(())
}
