use super::{
    AgentOperationDelivery, AgentOperationFailure, AgentOperationIntent, AgentOperationRecord,
};
use crate::SandboxModelError;
use crate::agent_operation_delivery::{OperationDeliveryEvidence, valid_operation_delivery};
use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_validation_spec.rs");

/// Retained operation fields checked after admitting the intent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OperationRecordEvidence<'a> {
    pub sequence: u64,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub state: AgentOperationDelivery,
    pub dispatch_fenced_at: &'a str,
    pub write_confirmed_at: Option<&'a str>,
    pub execution_observed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
    pub failure: Option<&'a AgentOperationFailure>,
}

/// Reject malformed recorded fields before checking the exact delivery shape.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_record_validation_rule(record, result)))]
pub fn validate_operation_record(
    record: OperationRecordEvidence<'_>,
) -> Result<(), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent.operation");
        reveal_strlit("agent.operation.state");
    }

    if record.sequence == 0
        || record.runtime_generation == 0
        || record.turn_sequence == 0
        || seconds_from_rfc3339(record.dispatch_fenced_at).is_none()
        || match record.write_confirmed_at {
            Some(at) => seconds_from_rfc3339(at).is_none(),
            None => false,
        }
        || match record.execution_observed_at {
            Some(at) => seconds_from_rfc3339(at).is_none(),
            None => false,
        }
        || match record.failed_at {
            Some(at) => seconds_from_rfc3339(at).is_none(),
            None => false,
        }
        || match record.failure {
            Some(failure) => failure.validate().is_err(),
            None => false,
        }
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.operation",
        });
    }

    if !valid_operation_delivery(
        record.state,
        OperationDeliveryEvidence {
            write: record.write_confirmed_at.is_some(),
            execution: record.execution_observed_at.is_some(),
            failed_at: record.failed_at.is_some(),
            failure: record.failure.is_some(),
        },
    ) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.operation.state",
        });
    }
    Ok(())
}

/// Initialize a dispatch with the supplied inputs and empty later evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures initial_operation_record_rule(
    sequence, runtime_generation, turn_sequence, intent, dispatch_fenced_at, record
)))]
pub fn initial_operation_record(
    sequence: u64,
    runtime_generation: u64,
    turn_sequence: u64,
    intent: AgentOperationIntent,
    dispatch_fenced_at: String,
) -> AgentOperationRecord {
    AgentOperationRecord {
        sequence,
        runtime_generation,
        turn_sequence,
        intent,
        state: AgentOperationDelivery::DispatchFenced,
        dispatch_fenced_at,
        write_confirmed_at: None,
        execution_observed_at: None,
        failed_at: None,
        failure: None,
    }
}
