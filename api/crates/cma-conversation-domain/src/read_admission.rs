//! Who may read an Agent, who may answer an approval, and what a reader gets to see.

use crate::read_authority::ResponseAudience;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_admission_spec.rs");

/// The capabilities of a caller that open an Agent for reading.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderCapabilities {
    pub own_sandboxes: bool,
    pub binding_conversations: bool,
    pub read_all: bool,
    pub control_any: bool,
}

/// How widely a log event may be shown.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventScope {
    /// Kept only for the service itself.
    Internal,
    /// Only for the owner.
    Owner,
    /// Tool work, for the owner and for the conversation of a binding.
    Tools,
    Everyone,
}

/// Who sends the answer to an approval.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalSender {
    Person,
    /// An Agent key whose identity is known.
    KnownKey,
    /// An Agent key without an identity.
    UnknownKey,
    /// The request does not say who sends it.
    Unnamed,
}

/// What an answer to an approval still needs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Accept,
    /// The key must be allowed for this Sandbox.
    CheckKey,
    Refuse,
}

/// The records behind a held answer, each compared with the current one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldLineage {
    pub same_agent: bool,
    pub same_sandbox: bool,
    pub same_workspace: bool,
    pub same_worktree: bool,
}

/// Which source serves a page of a transcript.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSource {
    /// The page names a position that the Agent does not have.
    Refuse,
    Earlier(u64),
    Current,
}

// Rule — A caller may read Agents with at least one of four capabilities: its own Sandboxes, conversations of a binding, all Sandboxes, or control of any Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures agent_reader_rule(held, admitted),
))]
pub fn admits_agent_reader(held: ReaderCapabilities) -> bool {
    held.own_sandboxes || held.binding_conversations || held.read_all || held.control_any
}

// Rule — An internal event is never shown. The owner sees all others, a binding also sees tool work, and everybody else sees only shared events.
#[cfg_attr(verus_keep_ghost, verus_spec(visible =>
    ensures visible_event_rule(scope, audience, visible),
))]
pub fn event_is_visible(scope: EventScope, audience: ResponseAudience) -> bool {
    match scope {
        EventScope::Internal => false,
        EventScope::Owner => matches!(audience, ResponseAudience::Personal),
        EventScope::Tools => !matches!(audience, ResponseAudience::Shared),
        EventScope::Everyone => true,
    }
}

// Rule — A person may answer an approval. A known Agent key must be checked, and an unknown one is refused. An unnamed sender is accepted only for a retained or internal request.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures approval_answer_rule(sender, retained, answer),
))]
pub fn approval_answer(sender: ApprovalSender, retained: bool) -> ApprovalAnswer {
    match sender {
        ApprovalSender::Person => ApprovalAnswer::Accept,
        ApprovalSender::KnownKey => ApprovalAnswer::CheckKey,
        ApprovalSender::Unnamed if retained => ApprovalAnswer::Accept,
        ApprovalSender::UnknownKey | ApprovalSender::Unnamed => ApprovalAnswer::Refuse,
    }
}

// Rule — A held answer stays readable only while the Agent, its Sandbox, its Workspace and its worktree are the same records.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures held_lineage_rule(held, current),
))]
pub fn held_lineage_is_current(held: HeldLineage) -> bool {
    held.same_agent && held.same_sandbox && held.same_workspace && held.same_worktree
}

// Rule — A page up to a later position than the head is refused. An earlier position reads the log up to there, and everything else reads the current transcript.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures page_source_rule(through, head, source),
))]
pub fn transcript_page_source(through: Option<u64>, head: u64) -> PageSource {
    match through {
        Some(through) if through > head => PageSource::Refuse,
        Some(through) if through < head => PageSource::Earlier(through),
        _ => PageSource::Current,
    }
}
