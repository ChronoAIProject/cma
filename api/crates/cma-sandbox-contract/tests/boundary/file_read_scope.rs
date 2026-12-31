use cma_sandbox_contract::file_read_diagnostics::{
    file_read_elapsed_micros, file_read_result_outcome, file_read_transport_stage,
    FileReadTransport, Outcome, Stage, TransportPhase,
};

#[test]
fn only_read_and_status_transports_produce_stages() {
    use FileReadTransport::{Other, Read, Status};
    use TransportPhase::{Control, Endpoint};
    assert_eq!(
        file_read_transport_stage(Status, Endpoint),
        Some(Stage::StatusEndpoint)
    );
    assert_eq!(
        file_read_transport_stage(Status, Control),
        Some(Stage::StatusControl)
    );
    assert_eq!(
        file_read_transport_stage(Read, Endpoint),
        Some(Stage::ReadEndpoint)
    );
    assert_eq!(
        file_read_transport_stage(Read, Control),
        Some(Stage::ReadControl)
    );
    assert_eq!(file_read_transport_stage(Other, Control), None);
}

#[test]
fn elapsed_microseconds_saturate_without_wrap() {
    assert_eq!(file_read_elapsed_micros(37), 37);
    assert_eq!(file_read_elapsed_micros(u64::MAX as u128 + 1), u64::MAX);
    assert_eq!(file_read_elapsed_micros(u128::MAX), u64::MAX);
}

#[test]
fn read_result_outcome_distinguishes_returned_values_from_errors() {
    assert_eq!(
        file_read_result_outcome(&Ok::<_, ()>(42)),
        Outcome::Completed
    );
    assert_eq!(
        file_read_result_outcome(&Err::<(), _>("unavailable")),
        Outcome::Error
    );
}
