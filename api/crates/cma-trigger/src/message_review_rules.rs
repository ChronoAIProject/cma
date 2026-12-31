//! Decide when a Launch follows the recorded result of its first message.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("message_review_rules_spec.rs");

/// The delivery that the Agent has recorded for the first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedDelivery {
    Queued,
    DispatchFenced,
    WriteConfirmed,
    ExecutionObserved,
    Completed,
    Failed,
    RecoveryRequired,
}

/// A Launch that waits for the result of its first message, and the Agent
/// record that was read for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageReview<'a> {
    pub launch_owner: &'a str,
    pub agent_owner: &'a str,
    pub launch_agent: &'a str,
    pub agent: &'a str,
    /// The recovery generation that the Launch has seen.
    pub seen: u32,
    /// The recovery generation of the Agent's record.
    pub recorded: u32,
    pub delivery: RecordedDelivery,
}

// Rule — A Launch follows its first message only for its own Agent and owner, and only when the record has a result: the Agent worked on the message, or its delivery ended as failed. A newer recovery generation counts for every state except an unclear one. An unclear message never moves the Launch.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures follow_message_rule(review, follows)))]
pub fn follow_message(review: MessageReview<'_>) -> bool {
    review.launch_owner == review.agent_owner
        && review.launch_agent == review.agent
        && match review.delivery {
            RecordedDelivery::RecoveryRequired => false,
            RecordedDelivery::ExecutionObserved
            | RecordedDelivery::Completed
            | RecordedDelivery::Failed => review.recorded >= review.seen,
            RecordedDelivery::Queued
            | RecordedDelivery::DispatchFenced
            | RecordedDelivery::WriteConfirmed => review.recorded > review.seen,
        }
}

// Rule — The walk goes on after the last Launch that this round has passed, if the batch was full or the round ended before the end of the batch. Only a short batch that was passed completely was the end, and the walk starts again.
#[cfg_attr(verus_keep_ghost, verus_spec(more => ensures walk_goes_on_rule(read, passed, batch, more)))]
pub fn walk_goes_on(read: usize, passed: usize, batch: u16) -> bool {
    read >= batch as usize || passed < read
}
