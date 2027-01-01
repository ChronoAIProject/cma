use cma_sandbox_contract::workspace_prepare_observation::{
    initialization_plan, observation_for, ObservationEvent,
};
use vstd::prelude::*;

verus! {

pub fn check_workspace_initialization() {
    let scoped = initialization_plan(true);
    let unscoped = initialization_plan(false);
    assert(scoped is MarkTransport && unscoped is Direct); // checks workspace_initialization_rule with workspace_prepare_observation_client::check_workspace_initialization in workspace_prepare_observation::initialization_records_transport_only_inside_its_marker
}

pub fn check_workspace_observation() {
    let unrelated = observation_for(ObservationEvent::NativeTransport { initializing: false });
    let transport = observation_for(ObservationEvent::NativeTransport { initializing: true });
    let inspection = observation_for(ObservationEvent::Inspection);
    let receipt = observation_for(ObservationEvent::InvalidReceipt);
    let ghost exact_transport = transport.is_some()
        && transport.unwrap().stage is PrepareRpc
        && transport.unwrap().code is Transport
        && transport.unwrap().wire_retryable.is_none();
    let ghost exact_inspection = inspection.is_some()
        && inspection.unwrap().stage is RuntimeInspection
        && inspection.unwrap().code is Local
        && inspection.unwrap().wire_retryable.is_none();
    let ghost exact_receipt = receipt.is_some()
        && receipt.unwrap().stage is ReceiptValidation
        && receipt.unwrap().code is InvalidReceipt
        && receipt.unwrap().wire_retryable.is_none();
    assert(unrelated.is_none() && exact_transport && exact_inspection && exact_receipt); // checks workspace_observation_rule with workspace_prepare_observation_client::check_workspace_observation in workspace_prepare_observation::events_preserve_result_and_the_last_observation
}

}
