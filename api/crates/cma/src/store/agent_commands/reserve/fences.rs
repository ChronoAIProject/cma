use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservation};
use mongodb::bson::{Bson, Document};

use super::ApplyError;

pub(super) fn require_sandbox_fence(
    parent_row: &Document,
    expected: Option<u64>,
) -> Result<(), ApplyError> {
    if let Some(expected) = expected {
        let current = match parent_row.get("op_lease") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Document(lease)) => match lease.get("op_fence") {
                Some(Bson::Int32(value)) if *value > 0 => *value as u64,
                Some(Bson::Int64(value)) if *value > 0 => *value as u64,
                _ => return Err(CommandLedgerError::Corrupt.into()),
            },
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        if current != expected {
            return Err(CommandLedgerError::StaleClaim.into());
        }
    }
    Ok(())
}

pub(super) fn require_admission_fence(
    result: mongodb::error::Result<mongodb::results::UpdateResult>,
    condition: &'static str,
    request: &CommandReservation,
    agent_revision: u64,
    sandbox_revision: u64,
) -> Result<(), ApplyError> {
    let (matched, driver_code) = match &result {
        Ok(update) if update.matched_count == 1 => return Ok(()),
        Ok(_) => (Some(false), None),
        Err(error) => (
            None,
            crate::store::member_write_diagnostics::driver_code(error),
        ),
    };
    tracing::info!(
        agent_hash = %request.admission_agent_hash(),
        condition,
        expected_agent_revision = request.expected_agent_revision,
        observed_agent_revision = agent_revision,
        expected_sandbox_revision = request.parent.expected_revision,
        observed_sandbox_revision = sandbox_revision,
        fence_matched = matched,
        driver_code,
        "Command admission write fence refused"
    );
    result?;
    Err(CommandLedgerError::Conflict.into())
}
