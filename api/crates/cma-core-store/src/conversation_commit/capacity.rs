//! Settle a conversation whose log has no more room.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentConversationCapacitySettlement, SandboxStoreError},
    AgentUpdateOutcome,
};

use super::{
    commit_checkpoint,
    rules::{settles_smaller, SettlementEnd},
    Authority, CheckpointCommit, ConversationCommitPort,
};

type Settled = Result<AgentUpdateOutcome, SandboxStoreError>;

/// Store the end of a full conversation in the largest form that its log still holds.
// formal: no decision — Describe one form as a checkpoint. settle_within chooses the form.
pub async fn commit_capacity<A: ConversationCommitPort>(
    application: &A,
    settlement: AgentConversationCapacitySettlement,
) -> Settled {
    let commit = |form: &AgentConversationCapacitySettlement| {
        let commit = CheckpointCommit {
            current: form.current().clone(),
            previous: form.previous().cloned(),
            next: form.checkpoint().clone(),
            mutation: Some(form.mutation().clone()),
            authority: Authority::Capacity(Box::new(form.clone())),
        };
        commit_checkpoint(application, commit)
    };
    let smaller = AgentConversationCapacitySettlement::compact_failure;
    settle_within(settlement, commit, smaller).await
}

/// Commit this form, and its next smaller one only after the log had no room for it.
// formal: core — Commit one form at a time and end with the first answer that is not a lack of room. | Supplied asynchronous commit | Without a smaller form the refusal is the answer. | conversation_commit::rules::settles_smaller
pub async fn settle_within<'a, T>(
    mut form: T,
    commit: impl Fn(&T) -> BoxFuture<'a, Settled>,
    smaller: impl Fn(&T) -> Result<Option<T>, SandboxStoreError>,
) -> Settled {
    loop {
        let answer = commit(&form).await;
        if !settles_smaller(settlement_end(&answer)) {
            return answer;
        }
        match smaller(&form)? {
            Some(next) => form = next,
            None => return answer,
        }
    }
}

// formal: blocked — Name a stored settlement, a lack of room and every other refusal. | Layer 2 errors | What follows is decided by conversation_commit::rules::settles_smaller. | conversation_commit::a_full_log_takes_the_next_smaller_settlement
fn settlement_end(answer: &Settled) -> SettlementEnd {
    match answer {
        Ok(_) => SettlementEnd::Stored,
        Err(SandboxStoreError::AgentLogCapacityExceeded) => SettlementEnd::Full,
        Err(_) => SettlementEnd::Refused,
    }
}
