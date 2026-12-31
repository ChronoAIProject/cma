use cma_operation_runner::agent_ownership::diagnostic_rules::{
    applied_outcome, cleanup_record, event_record, settlement_outcome, NegotiationEvent,
};
use cma_operation_runner::agent_ownership::Settlement as RecordedSettlement;
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailureReason as EventReason, ReceiverCleanup as RecordedCleanup,
};

use cma_operation_runner::agent_ownership::diagnostic_rules::{failure_is_recorded, recording_end};

verus! {

pub fn check_receiver_records() {
    let applied = applied_outcome(true);
    let rejected = applied_outcome(false);
    assert(applied@ == "applied"@ && rejected@ == "rejected"@); // checks applied_outcome_result with check_receiver_records in diagnostic_rules::a_challenge_lease_is_applied_or_rejected
    let released = settlement_outcome(RecordedSettlement::Released);
    let superseded = settlement_outcome(RecordedSettlement::Superseded { newer_epoch: 7 });
    assert(released@ == "released"@ && superseded@ == "superseded"@); // checks settlement_outcome_result with check_receiver_records in diagnostic_rules::a_settlement_is_recorded_under_its_kind
    let missing = cleanup_record(RecordedCleanup::NoReceiver);
    let paused = cleanup_record(RecordedCleanup::StoppedAfterPause);
    assert(missing is None && paused is Some && paused->Some_0.0@ == "stopped_after_pause"@); // checks cleanup_record_result with check_receiver_records in diagnostic_rules::every_proof_of_a_stopped_receiver_has_its_own_name
    let stored = event_record(NegotiationEvent::Recorded);
    let unstored = event_record(NegotiationEvent::Unconfirmed(EventReason::Deadline));
    assert(!stored.warns && unstored.warns && stored.reason is None && unstored.reason == Some(EventReason::Deadline)); // checks event_record_result with check_receiver_records in diagnostic_rules::only_a_stored_failure_is_information
}

pub fn check_failure_record() {
    let written = failure_is_recorded(Some(true));
    let disabled = failure_is_recorded(Some(false));
    let storeless = failure_is_recorded(None);
    assert(written && !disabled && !storeless); // checks recorded_failure_result with check_failure_record in diagnostic_rules::only_an_enabled_store_records_a_failure
    let recorded = recording_end(Ok(()));
    let unconfirmed = recording_end(Err(EventReason::Deadline));
    assert(recorded is Recorded && unconfirmed == NegotiationEvent::Unconfirmed(EventReason::Deadline)); // checks recording_end_result with check_failure_record in diagnostic_rules::an_unconfirmed_write_keeps_its_reason
}

}
