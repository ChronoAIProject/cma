//! Decide who may confirm a prompt's permission, and what follows when the
//! prompt could not begin.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_start_rules_spec.rs");

/// What happens to a message whose prompt was not begun.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnbegunPrompt {
    /// The command stays queued and is tried again on a new attachment.
    StaysQueued,
    /// The caller learns that nothing was sent.
    Refused,
}

/// The owner that resolved the attachment for a message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmingOwner<'a> {
    /// The Agent that this owner writes for.
    pub agent: &'a str,
    /// The ownership has not ended yet.
    pub live: bool,
}

// Rule — The permission is written only for the attachment that was resolved for this message, and only by a live owner of this very Agent. An Agent without an owner record has only its attachment to check.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures confirmation_rule(owner, agent, same_attachment, allowed)))]
pub fn may_confirm(owner: Option<ConfirmingOwner<'_>>, agent: &str, same_attachment: bool) -> bool {
    same_attachment
        && match owner {
            Some(owner) => owner.live && owner.agent == agent,
            None => true,
        }
}

// Rule — A claimed command keeps its message queued, because its worker tries again. Without a claim nobody would, so the caller is told.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unbegun_prompt_rule(claimed, result)))]
pub fn unbegun_prompt(claimed: bool) -> UnbegunPrompt {
    if claimed {
        UnbegunPrompt::StaysQueued
    } else {
        UnbegunPrompt::Refused
    }
}
