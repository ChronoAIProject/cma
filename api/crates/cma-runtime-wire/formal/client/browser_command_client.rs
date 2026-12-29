use cma_runtime_wire::browser_control::{
    browser_control_identifier, command_fields_allowed, BrowserControlCommand,
};

verus! {

pub fn check_browser_command_fields(
    command: BrowserControlCommand, context: bool, operation: bool,
    revision: bool, lease: bool, input: bool,
) {
    use BrowserControlCommand::*;
    let accepted = command_fields_allowed(command, context, operation, revision, lease, input);
    let ghost expected = match (command, input, lease, revision) {
        (Status, false, false, false) => true,
        (Acquire, false, _, true) => context && operation,
        (Input, true, true, true) => context && operation,
        (Renew | Return, false, true, true) => context && operation,
        _ => false,
    };
    assert(accepted == expected); // checks command_fields_rule with check_browser_command_fields in browser_command::command_fields_enforce_all_presence_combinations
}

pub fn check_browser_control_selector(value: &str, maximum: usize) {
    let accepted = browser_control_identifier(value, maximum);
    let ghost bytes = value.spec_bytes();
    let ghost bad = exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte != b'-' && !(b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z')
    };
    assert(accepted == (0 < bytes.len() <= maximum && !bad)); // checks browser_control_identifier_rule with check_browser_control_selector in browser_command::actor_and_client_keep_distinct_byte_limits
}

}
