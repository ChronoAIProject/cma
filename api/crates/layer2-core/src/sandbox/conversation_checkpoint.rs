//! Recover an existing private prefix across append-only connection publications.

use cma_conversation_domain::message_checkpoint::{
    checkpoint_recovery, reconnection_row, CheckpointRecovery,
};

use super::store_error;
use crate::sandbox::agent_log_projection::retained_work_event;
use crate::sandbox::store::{
    conversation_position, AgentConversationUpdateStore, AgentMessageCheckpoint, MAX_PAGE_SIZE,
};
use crate::sandbox::{Agent, AgentConversationError, AgentMessageAssembly};

pub(super) async fn recover_assembly(
    store: &dyn AgentConversationUpdateStore,
    current: &Agent,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<AgentMessageAssembly, AgentConversationError> {
    let Some(checkpoint) = checkpoint else {
        return Ok(AgentMessageAssembly::default());
    };
    let stale = || {
        AgentConversationError::Corrupt("active message checkpoint has a stale log anchor".into())
    };
    // Older writers can append reconnection evidence without advancing the sidecar.
    // Validate only a bounded suffix; normal chunks still perform no history read.
    // The next checkpoint commit CASes both the captured Agent and original sidecar,
    // so another publication during this read forces an ordinary recorder retry.
    let count = match checkpoint_recovery(
        checkpoint.anchor(),
        conversation_position(current),
        MAX_PAGE_SIZE,
    ) {
        CheckpointRecovery::Restore => return Ok(checkpoint.assembly.clone()),
        CheckpointRecovery::StartEmpty => return Ok(AgentMessageAssembly::default()),
        CheckpointRecovery::Stale => return Err(stale()),
        CheckpointRecovery::CheckRows(count) => count,
    };
    let suffix = store
        .agent_log(&current.id, checkpoint.after_seq, count)
        .await
        .map_err(store_error)?;
    if suffix.len() != usize::from(count)
        || suffix.iter().enumerate().any(|(index, entry)| {
            let publishes =
                retained_work_event(&entry.kind, "work_step_completed", "publish_connection")
                    || retained_work_event(&entry.kind, "work_step_failed", "publish_connection");
            !reconnection_row(
                checkpoint.after_seq,
                index,
                entry.agent_id == current.id,
                entry.seq,
                publishes,
            )
        })
    {
        return Err(stale());
    }
    Ok(checkpoint.assembly.clone())
}
