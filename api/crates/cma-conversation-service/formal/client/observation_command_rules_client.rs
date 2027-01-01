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

}
