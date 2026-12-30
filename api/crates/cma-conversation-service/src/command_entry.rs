//! Admission routing for command readiness and post-claim execution.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_entry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandEntry {
    RefuseChannel,
    FirstMessage,
    ResourceAuthority,
}

// Rule — A channel actor is refused before first-message or resource authority can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_entry_rule(channel, first_message, result)))]
pub fn command_entry(channel: bool, first_message: bool) -> CommandEntry {
    if channel {
        CommandEntry::RefuseChannel
    } else if first_message {
        CommandEntry::FirstMessage
    } else {
        CommandEntry::ResourceAuthority
    }
}
