use cma_conversation_service::observation_command_rules::*;
use vstd::prelude::*;

verus! {

pub fn command_request_checks_the_full_identifier_byte_bound() {
    let first = response_read_id(&[b'x']);
    let full = response_read_id(&[b'x'; 256]);
    let empty = response_read_id(&[]);
    let too_long = response_read_id(&[b'x'; 257]);
    assert(first && full && !empty && !too_long); // checks response_read_id_rule with observation_command_rules_client::command_request_checks_the_full_identifier_byte_bound in observation_command_rules::command_request_checks_the_full_identifier_byte_bound
}

pub fn observation_command_batch_keeps_the_cap_and_the_original_received_request() {
    let empty = observation_command_batch::<u64, u8>(4, 5, None);
    let full = observation_command_batch::<u64, u8>(5, 5, None);
    let packet = observation_command_batch::<u64, u8>(4, 5, Some(Ok(91)));
    let finished = observation_command_batch::<u64, u8>(4, 5, Some(Err(7)));
    assert(empty is Poll && full is Dispatch && finished is Dispatch && (packet matches ObservationCommandBatch::Append(item) && item == 91)); // checks observation_command_batch_rule with observation_command_rules_client::observation_command_batch_keeps_the_cap_and_the_original_received_request in observation_command_rules::observation_command_batch_keeps_the_cap_and_the_original_received_request
}

pub fn observation_command_reply_returns_the_original_record_or_original_error() {
    let found = observation_command_reply(Some(Ok::<u64, u8>(7)));
    let failed = observation_command_reply(Some(Err::<u64, u8>(19)));
    let missing = observation_command_reply::<u64, u8>(None);
    assert((found matches ObservationCommandReply::Retained(Ok(record)) && record == 7) && (failed matches ObservationCommandReply::Retained(Err(error)) && error == 19) && missing is Missing); // checks observation_command_reply_rule with observation_command_rules_client::observation_command_reply_returns_the_original_record_or_original_error in observation_command_rules::observation_command_reply_returns_the_original_record_or_original_error
}

}
