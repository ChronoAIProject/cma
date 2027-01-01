pub use cma_sandbox_domain::runtime_recovery_agents::recover_agent;

#[cfg(test)]
use super::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, FirstMessageDelivery, Sandbox, SandboxStatus,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{
        agent, checkpoint, retained_launch_home, sandbox, IDLE_AT, NOW,
    };
    use crate::sandbox::FirstMessageRecord;

    #[test]
    fn runtime_loss_keeps_queued_first_input_only_with_a_credentialed_retained_home() {
        let mut parent = sandbox();
        parent.lifecycle.checkpoints.latest = Some(checkpoint(1, IDLE_AT));
        let mut original = agent("agt_a", "conversation-a", 7);
        let first = FirstMessageRecord::new("launch-original", "First prompt", IDLE_AT).unwrap();
        original.conversation.first_message = Some(first.clone());

        let (stopped, logs) = recover_agent(&parent, &original, NOW, false).unwrap();
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(AgentStopReason::RuntimeLost));
        assert_eq!(
            stopped.conversation.conversation_id,
            original.conversation.conversation_id
        );
        assert_eq!(
            stopped.conversation.runtime_generation,
            original.conversation.runtime_generation
        );
        let failed = stopped.conversation.first_message.unwrap();
        assert_eq!(failed.origin_key, first.origin_key);
        assert_eq!(failed.state, FirstMessageDelivery::Failed);
        assert_eq!(failed.failure.unwrap().code, "runtime_lost");
        assert!(matches!(
            logs.first(),
            Some(AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                ..
            })
        ));

        parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
        parent.validate().unwrap();
        let (paused, _) = recover_agent(&parent, &original, NOW, false).unwrap();
        assert_eq!(paused.status, AgentStatus::Paused);
        assert_eq!(
            paused.conversation.conversation_id,
            original.conversation.conversation_id
        );
        assert_eq!(paused.conversation.runtime_generation, Some(5));
        assert_eq!(paused.conversation.first_message, Some(first));

        parent.credential.current = None;
        parent.credential.delivered = false;
        parent.validate().unwrap();
        let (stopped, _) = recover_agent(&parent, &original, NOW, false).unwrap();
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(AgentStopReason::RuntimeLost));
        assert_eq!(
            stopped.conversation.first_message.unwrap().state,
            FirstMessageDelivery::Failed
        );
    }
}
