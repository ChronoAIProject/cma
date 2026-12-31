//! What the record of a cancelled queued message must show.

use crate::title_effect_intent::valid_title_holder;
use crate::title_sanitize::title_control;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cancellation_record_spec.rs");

/// The version of the retained cancellation record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CANCELLATION_VERSION: u16 = 1;

/// The cancelling command, compared with its retained cancellation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancellationRecord {
    pub version: u16,
    /// The cancellation names this command.
    pub own_command: bool,
    /// The command cancels another command than itself.
    pub other_target: bool,
    /// The retained digest is the one of this Agent and target.
    pub same_request: bool,
    /// The Agent has a readable creation time.
    pub dated: bool,
    /// The command is an interrupt.
    pub interrupt: bool,
    /// The command has its own response or its own turn.
    pub has_output: bool,
    /// The command completed without any recorded work.
    pub completed_unstarted: bool,
}

// Rule — An identity has a visible character, fits 256 UTF-8 bytes and has no control character.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures cancellation_identity_rule(id, valid),
))]
pub fn valid_cancellation_identity(id: &str) -> bool {
    valid_title_holder(id)
        && !id.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool =>
                ensures found == cancellation_control(character),
            ))]
            |character: char| title_control(character),
        )
}

// Rule — A cancellation names a positive signed revision of the queued message.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures cancellation_revision_rule(revision, valid),
))]
pub fn valid_cancellation_revision(revision: u64) -> bool {
    (1..=i64::MAX as u64).contains(&revision)
}

// Rule — A cancellation is a completed interrupt of another command. It has no response, turn or work of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures cancellation_record_rule(record, valid),
))]
pub fn valid_cancellation_record(record: CancellationRecord) -> bool {
    record.version == CANCELLATION_VERSION
        && record.own_command
        && record.other_target
        && record.same_request
        && record.dated
        && record.interrupt
        && !record.has_output
        && record.completed_unstarted
}

// Rule — The cancelled response belongs to the named command and response, and to a message of the same Agent and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures cancelled_response_rule(same_command, same_response, same_scope, message, valid),
))]
pub fn valid_cancelled_response(
    same_command: bool,
    same_response: bool,
    same_scope: bool,
    message: bool,
) -> bool {
    same_command && same_response && same_scope && message
}
