//! What runtime output proves about the prompt that caused it.

use crate::delivery_evidence::DeliveryStage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prompt_progress_spec.rs");

/// Which output shows that an operation ran.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationEvidence {
    /// The output of a prompt.
    Prompt,
    /// The interruption of a turn.
    Interruption,
    /// No output shows it, as for settings.
    Unseen,
}

/// How far the first message of an Agent got.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstMessageStage {
    Queued,
    Fenced,
    Written,
    Observed,
    Completed,
    Failed,
    Uncertain,
}

/// The queued message that an operation dispatched.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchMatch {
    None,
    One(usize),
    Ambiguous,
}

/// The records behind a conversation read, each compared with the current one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationSource {
    pub same_agent: bool,
    pub same_sandbox: bool,
    pub same_workspace: bool,
    /// The current worktree and the one that the Agent was created with.
    pub same_worktrees: bool,
    pub same_owner: bool,
}

// Rule — Output shows that an unsettled operation ran when it is the kind of output that this operation causes.
#[cfg_attr(verus_keep_ghost, verus_spec(observes =>
    ensures observed_operation_rule(needed, prompt, interruption, stage, observes),
))]
pub fn output_observes_operation(
    needed: OperationEvidence,
    prompt: bool,
    interruption: bool,
    stage: DeliveryStage,
) -> bool {
    let shown = match needed {
        OperationEvidence::Prompt => prompt,
        OperationEvidence::Interruption => interruption,
        OperationEvidence::Unseen => false,
    };
    shown
        && matches!(
            stage,
            DeliveryStage::Fenced | DeliveryStage::Written | DeliveryStage::Uncertain
        )
}

// Rule — Output of a prompt shows that a dispatched first message ran, as long as nobody saw that before.
#[cfg_attr(verus_keep_ghost, verus_spec(observes =>
    ensures observed_first_message_rule(stage, prompt, observes),
))]
pub fn output_observes_first_message(stage: FirstMessageStage, prompt: bool) -> bool {
    prompt
        && matches!(
            stage,
            FirstMessageStage::Fenced | FirstMessageStage::Written | FirstMessageStage::Uncertain
        )
}

// Rule — The end of a turn settles a first message that was dispatched and has no outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures settled_first_message_rule(stage, settles),
))]
pub fn turn_settles_first_message(stage: FirstMessageStage) -> bool {
    match stage {
        FirstMessageStage::Queued | FirstMessageStage::Completed | FirstMessageStage::Failed => {
            false
        }
        FirstMessageStage::Fenced
        | FirstMessageStage::Written
        | FirstMessageStage::Observed
        | FirstMessageStage::Uncertain => true,
    }
}

// Rule — An operation dispatched at most one queued message. More than one match is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures dispatch_match_rule(matches@, found),
))]
pub fn queued_dispatch_match(matches: &[usize]) -> DispatchMatch {
    if matches.is_empty() {
        DispatchMatch::None
    } else if matches.len() == 1 {
        DispatchMatch::One(matches[0])
    } else {
        DispatchMatch::Ambiguous
    }
}

// Rule — A failure class is recorded as it is when it has a visible character and fits 128 UTF-8 bytes.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures failure_class_rule(class, valid),
))]
pub fn valid_failure_class(class: &str) -> bool {
    class.as_bytes().len() <= 128
        && class.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(visible: bool =>
                ensures visible == !character.is_whitespace(),
            ))]
            |character: char| !character.is_whitespace(),
        )
}

// Rule — Recorded tool output is cut when the held text and the added text together exceed the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(cut =>
    ensures cut_tool_text_rule(held, added, limit, cut),
))]
pub fn tool_text_is_cut(held: usize, added: usize, limit: usize) -> bool {
    held.saturating_add(added) > limit
}

// Rule — Approval results go directly before the first event that ends the turn, or to the end when no event ends it.
#[cfg_attr(verus_keep_ghost, verus_spec(position =>
    ensures approval_position_rule(ends@, position),
))]
pub fn approval_position(ends: &[bool]) -> usize {
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= ends@.len(),
            forall |i: int| 0 <= i < position ==> !#[trigger] ends@[i],
        decreases ends@.len() - position,
    ))]
    while position < ends.len() {
        if ends[position] {
            return position;
        }
        position += 1;
    }
    position
}

// Rule — A conversation read is released only while the Agent, its place and its owner are the ones that were read.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures conversation_source_rule(source, current),
))]
pub fn conversation_source_is_current(source: ConversationSource) -> bool {
    source.same_agent
        && source.same_sandbox
        && source.same_workspace
        && source.same_worktrees
        && source.same_owner
}
