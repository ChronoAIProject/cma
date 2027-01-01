//! Decide whether a prompt may begin on an attached conversation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_permission_spec.rs");

/// What is known about the permission that the attachment left open because a
/// turn was running.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachPermission {
    /// The attachment left nothing open.
    Settled,
    /// The runtime acknowledged the recorded permission on this attachment.
    Confirmed,
    /// No acknowledgement: a refusal, silence, or a link that ended.
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptAttempt {
    Begin,
    /// The prompt frame was not begun, so the runtime cannot have received it.
    NotWritten,
}

/// What to do about the permission of one attachment.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionStep {
    Settled,
    Confirm,
    /// The attachment gave no answer in time.
    Unknown,
}

/// The result of handing the open permission to the runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionWrite {
    NotTried,
    Acknowledged,
    /// Refused before anything was written.
    Refused,
    /// Written, but not acknowledged.
    Unanswered,
}

// Rule — An attachment that defers no permission, or that reports none as open, is settled. A reported open one must be confirmed. Without a report in time it stays unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures permission_step_rule(defers, open, step)))]
pub fn permission_step(defers: bool, open: Option<bool>) -> PermissionStep {
    if !defers {
        return PermissionStep::Settled;
    }
    match open {
        Some(false) => PermissionStep::Settled,
        Some(true) => PermissionStep::Confirm,
        None => PermissionStep::Unknown,
    }
}

// Rule — Only the runtime's acknowledgement confirms an open permission. A refusal, silence, or a step that was never tried leaves it unconfirmed, and nothing confirms an unknown one.
#[cfg_attr(verus_keep_ghost, verus_spec(permission => ensures attach_permission_rule(step, write, permission)))]
pub fn attach_permission(step: PermissionStep, write: PermissionWrite) -> AttachPermission {
    match (step, write) {
        (PermissionStep::Settled, _) => AttachPermission::Settled,
        (PermissionStep::Confirm, PermissionWrite::Acknowledged) => AttachPermission::Confirmed,
        _ => AttachPermission::Unconfirmed,
    }
}

// Rule — A prompt begins only when the attachment left no permission open or the runtime confirmed it. In every other case its frame is not begun, so the prompt counts as not written.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures prompt_attempt_rule(permission, attempt)))]
pub fn prompt_attempt(permission: AttachPermission) -> PromptAttempt {
    match permission {
        AttachPermission::Settled | AttachPermission::Confirmed => PromptAttempt::Begin,
        AttachPermission::Unconfirmed => PromptAttempt::NotWritten,
    }
}

// Rule — A settled attachment or an acknowledged confirmation allows a prompt.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures settled_prompt_attempt_rule(step, write, attempt)))]
pub fn settled_prompt_attempt(step: PermissionStep, write: PermissionWrite) -> PromptAttempt {
    prompt_attempt(attach_permission(step, write))
}

// Rule — Keep the exact extended and ordinary frame deadlines.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures permission_delivery_seconds_rule(extended, seconds)))]
pub fn delivery_seconds(extended: bool) -> u64 {
    if extended { 15 } else { 2 }
}
