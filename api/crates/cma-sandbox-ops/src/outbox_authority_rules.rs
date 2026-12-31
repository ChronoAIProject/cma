//! Qualification of the captured debt authority and retained cleanup checkpoint.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_authority_rules_spec.rs");

// Rule — All routes of one compensation debt must share the resource owner, credential subject, authorization grant and credential incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_grant_authority_rule(owner, subject, grant, incarnation, result)))]
pub fn channel_grant_authority(owner: bool, subject: bool, grant: bool, incarnation: bool) -> bool {
    owner && subject && grant && incarnation
}

// Rule — A stored route must identify the exact owner both outside and inside the Bot, connection, channel and binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_route_identity_rule(row_owner, bot_owner, connection, channel, binding, result)))]
pub fn channel_route_identity(
    row_owner: bool,
    bot_owner: bool,
    connection: bool,
    channel: bool,
    binding: bool,
) -> bool {
    row_owner && bot_owner && connection && channel && binding
}

// Rule — Requalification may adopt a strictly newer version only after a reported version conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_requalify_rule(conflict, prior, observed, result)))]
pub fn channel_requalify(conflict: bool, prior: u64, observed: u64) -> bool {
    conflict && observed > prior
}

// Rule — The only lasting allocation fences are the Failed, Retiring and Retired Sandbox states.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_home_fenced_rule(status, result)))]
pub fn outbox_home_fenced(status: &str) -> bool {
    status == "failed" || status == "retiring" || status == "retired"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupCheckpointAction {
    Insert,
    RetainStored,
    RetainObserved,
    Replace,
}

// Rule — An already-persisted cleanup plan is never overwritten from a different base; replay of the identical observation returns it without a write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_checkpoint_action_rule(matches, result)))]
pub fn outbox_checkpoint_action(matches: Option<(bool, bool)>) -> CleanupCheckpointAction {
    match matches {
        None => CleanupCheckpointAction::Insert,
        Some((false, _)) => CleanupCheckpointAction::RetainStored,
        Some((true, true)) => CleanupCheckpointAction::RetainObserved,
        Some((true, false)) => CleanupCheckpointAction::Replace,
    }
}
