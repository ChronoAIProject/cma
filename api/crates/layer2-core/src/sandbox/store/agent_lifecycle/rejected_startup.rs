use super::{ActiveOpLease, Agent, AgentLogKind, SandboxStoreError};

impl Agent {
    /// Evidence that a numbered startup can settle before dispatch.
    pub fn startup_has_no_runtime_effects(&self) -> bool {
        self.work.receipts.is_empty()
            && self.work.cleanup_debt.is_empty()
            && self.work.original_open.is_none()
            && self.work.resolved_skills.is_none()
            && self.work.warm_conversation_id.is_none()
            && self.work.live_skills.is_empty()
            && self.conversation.conversation_id.is_none()
            && self.conversation.runtime_generation.is_none()
            && self.conversation.active_turn.is_none()
            && self.conversation.operation.is_none()
            && self.conversation.queued_messages.is_empty()
            && self.ready_at.is_none()
    }

    /// Build the terminal Agent and log entries for a fenced Workspace refusal.
    pub fn reject_startup_workspace(
        &self,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<(Self, Vec<crate::sandbox::AgentLogEntry>), SandboxStoreError> {
        use crate::sandbox::{
            AgentLogEntry, AgentPreparationStage, FirstMessageDelivery, TypedFailure,
        };

        let mut next = self.clone();
        let failure = TypedFailure {
            class: "agent_lineage_invalid".into(),
            detail: "agent parent records do not describe the same runtime resources".into(),
        };
        let corrupt = |error: crate::sandbox::SandboxModelError| {
            SandboxStoreError::Corrupt(error.to_string())
        };
        next.fail(failure.clone(), at.to_owned()).map_err(corrupt)?;
        next.work.settle(at.to_owned());
        next.hydrate_operation_fence(lease.op_fence);
        let mut kinds = vec![AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::WaitForWorkspace,
            failure,
        }];
        if let Some(message) = next
            .conversation
            .first_message
            .as_mut()
            .filter(|message| message.common_binding.is_some())
        {
            message
                .fail_common_before_dispatch(at.to_owned())
                .map_err(corrupt)?;
            kinds.push(AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            });
        }
        let logs = kinds
            .into_iter()
            .map(|kind| {
                let seq = next
                    .conversation
                    .last_seq
                    .checked_add(1)
                    .ok_or(SandboxStoreError::SequenceConflict)?;
                next.conversation.last_seq = seq;
                Ok(AgentLogEntry {
                    agent_id: next.id.clone(),
                    seq,
                    appended_at: at.to_owned(),
                    kind,
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?;
        Ok((next, logs))
    }
}
