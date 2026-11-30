use crate::sandbox::{
    Agent, AgentCleanupDebt, AgentStatus, AgentStopReason, AgentWorkReceipt, AgentWorkStep,
    SandboxModelError,
};

impl Agent {
    /// The initial Open intent is written only under its startup claim, after
    /// home materialization. A sole intent therefore excludes earlier writers.
    pub fn initial_open_lease_debt(&self) -> Option<&AgentCleanupDebt> {
        let [debt] = self.work.cleanup_debt.as_slice() else {
            return None;
        };
        (self.status == AgentStatus::Starting
            && self.work.step == AgentWorkStep::FenceInteraction
            && self.work.cleanup_not_before.is_some()
            && self.requested_stop_reason == Some(AgentStopReason::SandboxRetired)
            && self.ready_at.is_none()
            && self.work.warm_conversation_id.is_none()
            && self.conversation.conversation_id.is_none()
            && self.conversation.runtime_generation.is_none()
            && self.conversation.active_turn.is_none()
            && self.conversation.operation.is_none()
            && self.work.live_skills.is_empty()
            && self
                .work
                .receipts
                .iter()
                .any(|receipt| receipt.step == AgentWorkStep::MaterializeHome)
            && self.work.receipts.iter().all(|receipt| {
                matches!(
                    receipt.step,
                    AgentWorkStep::AddWorktree | AgentWorkStep::MaterializeHome
                )
            })
            && debt.step == AgentWorkStep::OpenConversation
            && layer3_adapter::AgentProcessAction::Open
                .incarnation(self.id.as_str(), &debt.operation_id)
                == Some(1))
        .then_some(debt)
    }

    /// Record the fenced Close after the runtime confirms the exact initial Open.
    pub fn complete_confirmed_initial_open_close(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let invalid = || SandboxModelError::invalid_value("agent.work.initial_open_close");
        if self.initial_open_lease_debt().is_none() || !self.work.owns(holder, fence) {
            return Err(invalid());
        }
        let close = self.close_process_request()?;
        let revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        let last_seq = self
            .conversation
            .last_seq
            .checked_add(2)
            .ok_or_else(invalid)?;
        self.work.cleanup_debt.clear();
        self.work.receipts.push(AgentWorkReceipt {
            step: AgentWorkStep::CloseProcess,
            operation_id: close.operation_id,
            request_sha256: close.request_sha256,
            completed_at: at.clone(),
        });
        self.work
            .schedule(AgentWorkStep::PublishStopped, at.clone());
        self.updated_at = at;
        self.revision = revision;
        self.conversation.last_seq = last_seq;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::store::{
        validate_agent_work_mutation, AgentWorkMutation, SandboxStoreError,
    };
    use crate::sandbox::{
        tests::{agent, worktree},
        AgentLogKind,
    };

    #[test]
    fn confirmed_initial_open_close_publishes_under_current_fence_or_keeps_deadline() {
        let start = "2026-09-05T00:00:00Z";
        let stop = "2026-09-05T00:00:10Z";
        let expiry = "2026-09-05T00:18:00Z";
        let mut current = agent();
        current.work.step = AgentWorkStep::OpenConversation;
        current.work.receipts.push(AgentWorkReceipt {
            step: AgentWorkStep::MaterializeHome,
            operation_id: format!("agent:{}:home:create:v1", current.id),
            request_sha256: "1".repeat(64),
            completed_at: start.into(),
        });
        current.work.cleanup_debt.push(AgentCleanupDebt {
            step: AgentWorkStep::OpenConversation,
            operation_id: layer3_adapter::AgentProcessAction::Open
                .operation_id(current.id.as_str(), 1),
            request_sha256: "2".repeat(64),
        });
        current
            .work
            .claim("startup".into(), start, expiry.into())
            .unwrap();
        current
            .request_stop(AgentStopReason::SandboxRetired, stop.into())
            .unwrap();
        let fence = current
            .work
            .claim("cleanup".into(), stop, expiry.into())
            .unwrap();
        let mut deferred = current.clone();
        deferred
            .work
            .advance("cleanup", fence, AgentWorkStep::CloseProcess, stop.into())
            .unwrap();
        assert_eq!(deferred.work.ready_at, expiry);
        assert_eq!(deferred.work.cleanup_debt, current.work.cleanup_debt);

        let mut closed = current.clone();
        assert!(closed
            .complete_confirmed_initial_open_close("startup", fence - 1, stop.into())
            .is_err());
        closed
            .complete_confirmed_initial_open_close("cleanup", fence, stop.into())
            .unwrap();
        assert_eq!(closed.work.step, AgentWorkStep::PublishStopped);
        assert_eq!(closed.work.ready_at, stop);
        assert!(closed.work.cleanup_debt.is_empty());
        assert_eq!(
            closed.requested_stop_reason,
            Some(AgentStopReason::SandboxRetired)
        );
        assert!(closed.conversation.runtime_generation.is_none());
        let mut worktree = worktree();
        worktree.agent_id = Some(current.id.clone());
        let mut mutation = AgentWorkMutation {
            expected_agent_revision: current.revision,
            holder: "cleanup".into(),
            fence,
            agent: closed,
            worktree: None,
            appended_at: stop.into(),
            sandbox_event: None,
            agent_logs: vec![
                AgentLogKind::WorkStepCompleted {
                    step: AgentWorkStep::FenceInteraction,
                },
                AgentLogKind::WorkStepCompleted {
                    step: AgentWorkStep::CloseProcess,
                },
            ],
        };
        let tail = current.conversation.last_seq;
        assert_eq!(
            validate_agent_work_mutation(&current, &worktree, tail, &mutation),
            Ok(())
        );
        mutation
            .agent
            .work
            .receipts
            .last_mut()
            .unwrap()
            .request_sha256 = "3".repeat(64);
        assert_eq!(
            validate_agent_work_mutation(&current, &worktree, tail, &mutation),
            Err(SandboxStoreError::Conflict)
        );
    }
}
