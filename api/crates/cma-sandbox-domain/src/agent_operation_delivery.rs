use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_operation_delivery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOperationDelivery {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "AgentOperationDelivery",
    rename = "AgentOperationDelivery",
    rename_all = "snake_case"
)]
enum AgentOperationDeliveryWire {
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

impl Serialize for AgentOperationDelivery {
    // formal: no decision — Use the Serde-derived tags for the stored delivery state.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentOperationDeliveryWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AgentOperationDelivery {
    // formal: no decision — Use the Serde-derived tags for the stored delivery state.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        AgentOperationDeliveryWire::deserialize(deserializer)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationDeliveryAction {
    ConfirmWrite,
    ObserveExecution,
    FailOrRequireRecovery,
    HoldDispatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationDeliveryEvidence {
    pub write: bool,
    pub execution: bool,
    pub failed_at: bool,
    pub failure: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiredPromptEvidence<'a> {
    pub state: AgentOperationDelivery,
    pub is_send_message: bool,
    pub write_confirmed: bool,
    pub execution_observed: bool,
    pub failure: Option<(&'a str, &'a str)>,
    pub recovered_at: Option<u64>,
    pub failed_at: Option<u64>,
}

// Rule — The current delivery state admits only the corresponding custody action.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures operation_delivery_action_rule(state, action, allowed)))]
pub const fn permits_operation_delivery(
    state: AgentOperationDelivery,
    action: OperationDeliveryAction,
) -> bool {
    use AgentOperationDelivery::{DispatchFenced, RecoveryRequired, WriteConfirmed};
    use OperationDeliveryAction::{ConfirmWrite, HoldDispatch, ObserveExecution};

    matches!(
        (state, action),
        (DispatchFenced, _)
            | (
                RecoveryRequired,
                ConfirmWrite | ObserveExecution | HoldDispatch
            )
            | (WriteConfirmed, ObserveExecution)
    )
}

// Rule — The delivery state determines which retained evidence fields are permitted.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_delivery_shape_rule(state, evidence, valid)))]
pub fn valid_operation_delivery(
    state: AgentOperationDelivery,
    evidence: OperationDeliveryEvidence,
) -> bool {
    use AgentOperationDelivery::*;

    let no_failure = !evidence.failed_at && !evidence.failure;
    match state {
        DispatchFenced => !evidence.write && !evidence.execution && no_failure,
        WriteConfirmed => evidence.write && !evidence.execution && no_failure,
        ExecutionObserved => evidence.execution && no_failure,
        PreWriteFailed => {
            !evidence.write && !evidence.execution && evidence.failed_at && evidence.failure
        }
        RecoveryRequired | RuntimeLost => {
            !evidence.execution && evidence.failed_at && evidence.failure
        }
    }
}

// Rule — The retired-link correction requires exact proof of non-delivery and a nondecreasing recovery time.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retired_prompt_recovery_rule(evidence, allowed)))]
pub fn valid_retired_prompt_recovery(evidence: RetiredPromptEvidence<'_>) -> bool {
    if !matches!(evidence.state, AgentOperationDelivery::RecoveryRequired)
        || !evidence.is_send_message
        || evidence.write_confirmed
        || evidence.execution_observed
    {
        return false;
    }
    let Some((code, detail)) = evidence.failure else {
        return false;
    };
    if code != "input_write_ambiguous"
        || detail != "runtime unavailable: conversation link has retired"
    {
        return false;
    }
    match (evidence.recovered_at, evidence.failed_at) {
        (Some(recovered), Some(failed)) => recovered >= failed,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandDeliverySource {
    Observed(AgentOperationDelivery),
    ReadDispatch,
}

// Rule — Use the recorded observation when it exists. Consult dispatch only if no delivery was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures command_delivery_source_rule(observed, source)))]
pub fn command_delivery_source(observed: Option<AgentOperationDelivery>) -> CommandDeliverySource {
    match observed {
        Some(delivery) => CommandDeliverySource::Observed(delivery),
        None => CommandDeliverySource::ReadDispatch,
    }
}
