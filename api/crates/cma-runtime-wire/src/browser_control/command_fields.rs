use super::BrowserControlCommand;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_fields_spec.rs");

// Rule — Match the command to its required and forbidden payload fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == command_fields_rule(command, context, operation, revision, lease, input),
))]
pub fn allowed(
    command: BrowserControlCommand,
    context: bool,
    operation: bool,
    revision: bool,
    lease: bool,
    input: bool,
) -> bool {
    use BrowserControlCommand::*;
    match command {
        Status => !revision && !lease && !input,
        Acquire => context && operation && revision && !input,
        Input => context && operation && revision && lease && input,
        Renew | Return => context && operation && revision && lease && !input,
    }
}

// Rule — Require a nonempty bounded ASCII alphanumeric or hyphen selector.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == browser_control_identifier_rule(value.spec_bytes(), maximum),
))]
pub fn valid_identifier(value: &str, maximum: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= maximum
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool =>
            ensures result == browser_control_id_byte(*byte),
        ))]
            |byte| byte.is_ascii_alphanumeric() || *byte == b'-',
        )
}
