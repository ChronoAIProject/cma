use cma_sandbox_contract::file_read_diagnostics::{
    FileReadTransport, Outcome, Stage, TransportPhase, file_read_elapsed_micros,
    file_read_result_outcome, file_read_transport_stage,
};
use vstd::prelude::*;

verus! {

pub fn check_file_read_stage() {
    let read = file_read_transport_stage(FileReadTransport::Read, TransportPhase::Endpoint);
    let status = file_read_transport_stage(FileReadTransport::Status, TransportPhase::Control);
    let other = file_read_transport_stage(FileReadTransport::Other, TransportPhase::Control);
    assert(read == Some(Stage::ReadEndpoint) && status == Some(Stage::StatusControl) && other.is_none()); // checks file_read_transport_stage_rule with file_read_diagnostics_client::check_file_read_stage in file_read_scope::only_read_and_status_transports_produce_stages
}

pub fn check_file_read_elapsed() {
    let exact = file_read_elapsed_micros(37);
    let saturated = file_read_elapsed_micros(u128::MAX);
    assert(exact == 37 && saturated == u64::MAX); // checks file_read_elapsed_rule with file_read_diagnostics_client::check_file_read_elapsed in file_read_scope::elapsed_microseconds_saturate_without_wrap
}

pub fn check_file_read_outcome() {
    let success = file_read_result_outcome(&Ok::<u64, u8>(42));
    let failure = file_read_result_outcome(&Err::<u64, u8>(9));
    assert(success is Completed && failure is Error); // checks file_read_outcome_rule with file_read_diagnostics_client::check_file_read_outcome in file_read_scope::read_result_outcome_distinguishes_returned_values_from_errors
}

}
