use super::{
    Agent, AgentLogKind, AgentOperationFailure, AgentStatus, AgentStopReason, FirstMessageDelivery,
    QueuedMessageState, Sandbox, SandboxModelError, SandboxStatus,
};

/// Derive one recovery mutation without replacing any durable conversation log.
pub(super) fn recover_agent(
    sandbox: &Sandbox,
    current: &Agent,
    at: &str,
    native_retirement_finality: bool,
) -> Result<(Agent, Vec<AgentLogKind>), SandboxModelError> {
    current.validate_conversation()?;
    let retiring = sandbox.status == SandboxStatus::Retiring;
    let retained_home = !retiring && sandbox.runtime_loss_retains_home();
    // Preserve unfinished creation and explicit cleanup. The new runtime generation
    // invalidates process receipts, while filesystem intents remain authoritative.
    if retained_home
        && (matches!(
            current.status,
            AgentStatus::Starting | AgentStatus::Stopping
        ) || current.requested_stop_reason.is_some())
    {
        let mut next = current.clone();
        next.work.lease = None;
        next.work.ready_at = at.into();
        if let Some(mut lease) = next.operation_lease().cloned() {
            // The next claim must advance the fence before using a new binding.
            lease.lease_until_ms = 0;
            next.hydrate_operation_lease(Some(lease));
        }
        let mut logs = Vec::new();
        if let Some(previous_generation) = current.conversation.runtime_generation {
            let runtime_generation = previous_generation
                .checked_add(1)
                .ok_or_else(invalid_sequence)?;
            next.conversation.runtime_generation = Some(runtime_generation);
            logs.push(AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            });
        }
        // Retain the admitted startup identity and conversation across runtime loss.
        // The next owner must prove its attachment before publishing Ready.
        next.conversation.last_seq = current
            .conversation
            .last_seq
            .checked_add(u64::try_from(logs.len()).map_err(|_| invalid_sequence())?)
            .ok_or_else(invalid_sequence)?;
        next.updated_at = at.into();
        next.revision = current
            .revision
            .checked_add(1)
            .ok_or_else(invalid_sequence)?;
        next.validate_conversation()?;
        return Ok((next, logs));
    }
    let covered = retained_home
        && current.status != AgentStatus::Starting
        && current.requested_stop_reason.is_none()
        && current.conversation.conversation_id.is_some();
    let mut next = current.clone();
    let mut logs = Vec::new();
    logs.extend(next.conversation.interrupt_active_turn());
    if let Some(operation) = next.conversation.operation.as_mut() {
        if operation.blocks_dispatch() {
            operation.retire_lost_runtime(AgentOperationFailure::new(
                "runtime_lost",
                "the runtime was lost before the message write outcome could be determined",
                at,
            )?)?;
            logs.push(AgentLogKind::OperationDeliveryChanged {
                operation_sequence: operation.sequence,
                operation: operation.intent.kind(),
                state: operation.state,
            });
        }
    }
    if let Some(first) = next.conversation.first_message.as_mut() {
        if !first.is_terminal() && (!covered || first.state != FirstMessageDelivery::Queued) {
            first.fail_runtime_loss(at.into())?;
            logs.push(AgentLogKind::FirstMessageChanged {
                state: first.state,
                recovery_generation: first.recovery_generation,
            });
        }
    }
    // Already attempted messages are retained in owner logs, never replayed from the queue.
    next.conversation
        .queued_messages
        .retain(|message| message.state == QueuedMessageState::Queued);
    if retiring {
        if !native_retirement_finality {
            next.conversation.queued_messages.clear();
        }
        if let Some(previous_generation) = current.conversation.runtime_generation {
            let runtime_generation = previous_generation
                .checked_add(1)
                .ok_or_else(invalid_sequence)?;
            next.conversation.runtime_generation = Some(runtime_generation);
            logs.push(AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            });
        }
    }
    if covered {
        let previous_generation = current
            .conversation
            .runtime_generation
            .ok_or_else(|| SandboxModelError::invalid_value("agent.runtime_generation"))?;
        let runtime_generation = previous_generation
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.runtime_generation"))?;
        next.conversation.runtime_generation = Some(runtime_generation);
        logs.push(AgentLogKind::RuntimeGenerationRetired {
            previous_generation,
            runtime_generation,
        });
        if next.status != AgentStatus::Paused {
            next.transition(AgentStatus::Paused, at.into(), None)?;
        }
    } else {
        let reason = next.requested_stop_reason.clone().unwrap_or(if retiring {
            AgentStopReason::SandboxRetired
        } else {
            AgentStopReason::RuntimeLost
        });
        next.transition(AgentStatus::Stopped, at.into(), Some(reason.clone()))?;
        logs.push(AgentLogKind::Stopped {
            reason: reason.as_str().into(),
        });
    }
    if next.status != current.status {
        logs.push(AgentLogKind::StatusChanged {
            from: current.status,
            to: next.status,
        });
    }
    if !covered {
        if let Some(skill) = next
            .work
            .live_skills
            .last_mut()
            .filter(|s| s.status == super::AgentSkillInstallStatus::Pending)
        {
            skill.status = super::AgentSkillInstallStatus::Failed;
            skill.error = Some("runtime_lost_before_skill_confirmation".into());
        }
    }
    next.work.settle(at.into());
    next.work.retire_runtime_effects(retained_home);
    next.updated_at = at.into();
    next.revision = current
        .revision
        .checked_add(1)
        .ok_or_else(|| SandboxModelError::invalid_value("agent.revision"))?;
    next.conversation.last_seq = current
        .conversation
        .last_seq
        .checked_add(u64::try_from(logs.len()).map_err(|_| invalid_sequence())?)
        .ok_or_else(invalid_sequence)?;
    next.validate_conversation()?;
    Ok((next, logs))
}

const fn invalid_sequence() -> SandboxModelError {
    SandboxModelError::invalid_value("agent.conversation.last_seq")
}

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
