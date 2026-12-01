//! Admission and receipts for whole-Sandbox retirement.

use std::time::{Duration, UNIX_EPOCH};

use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationFailure, AgentStatus, FirstMessageDelivery,
    FirstMessageFailure,
};
use layer2_core::{SandboxId, SubjectId};
use serde::{Deserialize, Serialize};

pub(crate) use super::home::{
    mark_home_released, original_home_targets, original_native_runtime_id, retirement_home_intent,
    retirement_home_payload_covers,
};

/// The caller must authenticate the request and resolve the actual Sandbox owner.
/// Reviewed admin and erasure callers still pass the owner of the sealed Sandbox.
#[derive(Debug)]
pub(crate) struct RetireRequest<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub member: &'a str,
    pub now_ms: i64,
}

#[derive(Debug)]
pub(crate) struct RetireTarget<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub op_id: &'a str,
    pub write_fence: u64,
}

/// The immutable accepted result. Keep this receipt after terminal publication
/// so the original acceptance can still be replayed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetirementReceipt {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub op_id: String,
    pub op_fence: u64,
    pub accepted_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RetirementOutcome {
    Sealed(RetirementReceipt),
    Replayed(RetirementReceipt),
    Retired {
        receipt: RetirementReceipt,
        purge_after: String,
    },
}

impl RetirementOutcome {
    pub(crate) fn receipt(&self) -> &RetirementReceipt {
        match self {
            Self::Sealed(receipt) | Self::Replayed(receipt) | Self::Retired { receipt, .. } => {
                receipt
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RetirementPublication {
    Pending,
    Retired { purge_after: String },
    StaleFence,
    Superseded,
}

pub(crate) enum RetireAdmission {
    Seal(ActiveOpLease),
    Replay,
}

impl RetireRequest<'_> {
    pub(crate) fn admit(
        &self,
        status: SandboxStatus,
        previous: Option<&ActiveOpLease>,
    ) -> Result<RetireAdmission, SandboxStoreError> {
        if self.now_ms < 0
            || [
                self.sandbox_id.as_str(),
                self.owner.as_str(),
                self.op_id,
                self.member,
            ]
            .into_iter()
            .any(|value| {
                value.is_empty()
                    || value.len() > 512
                    || value.trim() != value
                    || value.chars().any(char::is_control)
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "retirement request identity or time is invalid",
            ));
        }
        match admit(AdmissionState::new(status), AdmissionRequest::Retire) {
            AdmissionDecision::Admit | AdmissionDecision::Preempt => ActiveOpLease::successor(
                previous,
                self.op_id.to_owned(),
                MajorOpKind::RetireSandbox,
                self.member.to_owned(),
                self.now_ms,
            )
            .map(RetireAdmission::Seal)
            .ok_or(SandboxStoreError::Conflict),
            AdmissionDecision::Idempotent => Ok(RetireAdmission::Replay),
            AdmissionDecision::Conflict409 | AdmissionDecision::Gone410 => {
                Err(SandboxStoreError::Conflict)
            }
        }
    }
}

pub(crate) fn retirement_time(now_ms: i64, elapsed: Duration) -> Result<String, SandboxStoreError> {
    let millis = u64::try_from(now_ms)
        .map_err(|_| SandboxStoreError::InvalidTransaction("retirement time precedes the epoch"))?;
    let instant = UNIX_EPOCH
        .checked_add(Duration::from_millis(millis))
        .and_then(|time| time.checked_add(elapsed))
        .ok_or(SandboxStoreError::InvalidTransaction(
            "retirement timestamp overflow",
        ))?;
    Ok(layer2_core::rfc3339_at(instant))
}

/// Keep the preimage for command ledger settlement. Its active turn must have
/// a terminal event at a strictly later cursor in the same transaction.
pub(crate) fn terminal_agent(
    current: &Agent,
    at: &str,
) -> Result<(Agent, Vec<AgentLogEntry>), SandboxStoreError> {
    if current.status == AgentStatus::Deleted {
        return Err(SandboxStoreError::Conflict);
    }
    let mut next = current.clone();
    let mut events = Vec::new();
    if let Some(turn_sequence) = next.conversation.active_turn.take() {
        events.push(AgentLogKind::TurnInterrupted { turn_sequence });
    }
    let corrupt = |error: layer2_core::sandbox::SandboxModelError| {
        SandboxStoreError::Corrupt(error.to_string())
    };
    if let Some(operation) = next
        .conversation
        .operation
        .as_mut()
        .filter(|operation| operation.blocks_dispatch())
    {
        let failure = AgentOperationFailure::new(
            "runtime_lost",
            "The Sandbox was retired before the command completed.",
            at,
        )
        .map_err(corrupt)?;
        operation.retire_lost_runtime(failure).map_err(corrupt)?;
        events.push(AgentLogKind::OperationDeliveryChanged {
            operation_sequence: operation.sequence,
            operation: operation.intent.kind(),
            state: operation.state,
        });
    }
    if let Some(first) = next
        .conversation
        .first_message
        .as_mut()
        .filter(|first| !first.is_terminal())
    {
        first.validate().map_err(corrupt)?;
        // The existing runtime_lost disposition also covers a queued retry
        // whose prior attempt is recorded and whose dispatch fence was cleared.
        first.failure = Some(
            FirstMessageFailure::new(
                "runtime_lost",
                "The Sandbox was retired before the first message completed.",
                false,
                at,
            )
            .map_err(corrupt)?,
        );
        first.state = FirstMessageDelivery::Failed;
        first.failed_at = Some(at.into());
        first.validate().map_err(corrupt)?;
        events.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }
    events.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Deleted,
    });
    events.push(AgentLogKind::Deleted);
    let logs: Vec<AgentLogEntry> = events
        .into_iter()
        .enumerate()
        .map(|(offset, kind)| {
            let seq = current
                .conversation
                .last_seq
                .checked_add(offset as u64 + 1)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            Ok(AgentLogEntry {
                agent_id: current.id.clone(),
                seq,
                appended_at: at.into(),
                kind,
            })
        })
        .collect::<Result<_, SandboxStoreError>>()?;
    next.status = AgentStatus::Deleted;
    next.updated_at = at.into();
    next.deleted_at = Some(at.into());
    next.failure = None;
    next.requested_stop_reason = None;
    let held_fence = next.work.lease.as_ref().map_or(0, |lease| lease.fence);
    next.work.next_fence = next
        .work
        .next_fence
        .max(held_fence)
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    next.work.settle(at.into());
    next.hydrate_operation_fence(
        current
            .operation_fence()
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?,
    );
    next.conversation.turn_timeout = None;
    next.conversation.queued_messages.clear();
    next.conversation.last_seq = logs.last().ok_or(SandboxStoreError::SequenceConflict)?.seq;
    next.revision = current
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    Ok((next, logs))
}

#[cfg(test)]
pub(crate) fn first_message_retirement_cases(
    first: layer2_core::sandbox::FirstMessageRecord,
    dispatch_at: &str,
) -> [layer2_core::sandbox::FirstMessageRecord; 6] {
    let mut dispatched = first;
    dispatched
        .fence_dispatch_for(10, 3, 5, dispatch_at.into())
        .unwrap();
    let mut written = dispatched.clone();
    written.mark_write_confirmed(dispatch_at.into()).unwrap();
    let mut executing = written.clone();
    executing
        .mark_execution_observed(dispatch_at.into())
        .unwrap();
    let mut recovery = written.clone();
    recovery
        .require_recovery(
            FirstMessageFailure::new("test_write", "Write outcome unknown", false, dispatch_at)
                .unwrap(),
        )
        .unwrap();
    let mut pre_write_retry = dispatched.clone();
    pre_write_retry.retry_after_pre_write_failure().unwrap();
    let mut recovered_retry = recovery.clone();
    let digest = recovered_retry.payload_sha256.clone();
    recovered_retry
        .authorize_recovery(&digest, true, dispatch_at.into())
        .unwrap();

    [
        dispatched,
        written,
        executing,
        recovery,
        pre_write_retry,
        recovered_retry,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unsealed_status_admits_and_preserves_the_fence_high_water() {
        let id = SandboxId("sandbox".into());
        let owner = SubjectId::new("owner");
        let request = RetireRequest {
            sandbox_id: &id,
            owner: &owner,
            op_id: "retire",
            member: "manager",
            now_ms: 1_000,
        };
        let prior = ActiveOpLease::successor(
            None,
            "older".into(),
            MajorOpKind::ProvisionSandbox,
            request.member.into(),
            100,
        )
        .unwrap();
        for status in [
            SandboxStatus::Provisioning,
            SandboxStatus::Active,
            SandboxStatus::Pausing,
            SandboxStatus::Paused,
            SandboxStatus::Reviving,
            SandboxStatus::Rotating,
            SandboxStatus::Failed,
        ] {
            let RetireAdmission::Seal(lease) = request.admit(status, Some(&prior)).unwrap() else {
                panic!("unexpected replay from {status:?}");
            };
            assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
            assert_eq!(lease.op_fence, prior.op_fence + 1);
            assert_eq!(lease.op_id, request.op_id);
        }
        for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
            assert!(matches!(
                request.admit(status, Some(&prior)).unwrap(),
                RetireAdmission::Replay
            ));
        }
    }

    #[test]
    fn retention_time_rejects_negative_and_overflowing_instants() {
        assert!(retirement_time(-1, Duration::ZERO).is_err());
        assert!(retirement_time(i64::MAX, Duration::MAX).is_err());
        assert_eq!(
            retirement_time(1_000, Duration::from_secs(3)).unwrap(),
            "1970-01-01T00:00:04Z"
        );
    }

    fn starting_agent(at: &str) -> Agent {
        use layer2_core::profiles::{
            AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
        };
        use layer2_core::sandbox::{
            AgentOrigin, AgentWorkState, ConversationState, FirstMessageRecord,
        };
        use layer2_core::{AgentId, AgentProfileId, WorkspaceId, WorktreeId};
        Agent {
            id: AgentId("test-agent".into()),
            workspace_id: WorkspaceId("test-workspace".into()),
            worktree_id: WorktreeId("test-worktree".into()),
            sandbox_id: SandboxId("test-sandbox".into()),
            owner: SubjectId("test-owner".into()),
            creation_key: "test-creation".into(),
            creation_fingerprint: "a".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("test-profile".into()),
                revision: 1,
                digest: "b".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: None,
                    thinking_effort: ThinkingEffort::Medium,
                    permission_level: PermissionLevel::Guarded,
                    skills: Vec::new(),
                    system_prompt: String::new(),
                },
            },
            capabilities: Default::default(),
            status: AgentStatus::Starting,
            conversation: ConversationState {
                observations: Default::default(),
                settings: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                conversation_id: None,
                runtime_generation: None,
                last_seq: 0,
                first_message: Some(
                    FirstMessageRecord::new("test-first", "Synthetic first prompt.", at).unwrap(),
                ),
                active_turn: None,
                turn_timeout: None,
                operation: None,
                queued_messages: Vec::new(),
            },
            work: AgentWorkState::settled(at.into()),
            failure: None,
            title: None,
            created_at: at.into(),
            updated_at: at.into(),
            ready_at: None,
            stopped_at: None,
            requested_stop_reason: None,
            stop_reason: None,
            deleted_at: None,
            origin: AgentOrigin::Manual,
            revision: 1,
        }
    }

    #[test]
    fn retiring_a_starting_agent_clears_claimed_work_and_advances_its_fence() {
        use layer2_core::sandbox::{
            AgentOperationDelivery, AgentOperationIntent, AgentOperationRecord,
        };
        let at = "2026-11-01T00:00:00Z";
        let mut agent = starting_agent(at);
        agent.conversation.last_seq = 1;
        agent.conversation.operation = Some(
            AgentOperationRecord::new(
                1,
                1,
                1,
                AgentOperationIntent::SendMessage {
                    payload_sha256: "a".repeat(64),
                },
                at.into(),
            )
            .unwrap(),
        );
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
        let now_ms = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1000;
        let lease = ActiveOpLease::successor(
            None,
            format!("start:{}", agent.id),
            MajorOpKind::StartAgent,
            "test-worker".into(),
            now_ms,
        )
        .unwrap();
        let fence = lease.op_fence;
        agent.hydrate_operation_lease(Some(lease));
        let (terminal, events) = terminal_agent(&agent, at).unwrap();
        assert_eq!(terminal.status, AgentStatus::Deleted);
        assert!(terminal.operation_lease().is_none());
        assert!(terminal.operation_fence() > fence);
        assert!(terminal.work.lease.is_none());
        assert!(terminal.work.next_fence > fence);
        assert!(!terminal.work.owns("test-worker", fence));
        let first = terminal.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert_eq!(first.attempt, 0);
        assert_eq!(
            terminal.conversation.operation.as_ref().unwrap().state,
            AgentOperationDelivery::RuntimeLost
        );
        assert!(events.iter().any(|entry| matches!(
            entry.kind,
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence: 1,
                state: AgentOperationDelivery::RuntimeLost,
                ..
            }
        )));
        assert!(events.iter().any(|entry| matches!(
            entry.kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                ..
            }
        )));
        assert_eq!(terminal.conversation.last_seq, events.last().unwrap().seq);
        assert!(matches!(events.last().unwrap().kind, AgentLogKind::Deleted));
    }

    #[test]
    fn retirement_settles_retried_and_in_flight_first_messages_without_losing_dispatch_evidence() {
        let dispatch_at = "2026-11-01T00:00:01Z";
        let retire_at = "2026-11-01T00:00:03Z";
        let agent = starting_agent("2026-11-01T00:00:00Z");
        let initial = agent.conversation.first_message.clone().unwrap();
        for first in first_message_retirement_cases(initial, dispatch_at) {
            let mut current = agent.clone();
            current.conversation.last_seq = 12;
            if first.state == FirstMessageDelivery::ExecutionObserved {
                current.conversation.active_turn = first.turn_sequence;
            }
            current.conversation.first_message = Some(first.clone());
            let (retired, logs) = terminal_agent(&current, retire_at).unwrap();
            let result = retired.conversation.first_message.as_ref().unwrap();
            let mut evidence = result.clone();
            evidence.state = first.state;
            evidence.failed_at.clone_from(&first.failed_at);
            evidence.failure.clone_from(&first.failure);
            assert_eq!(evidence, first);
            assert_eq!(result.state, FirstMessageDelivery::Failed);
            assert_eq!(result.failed_at.as_deref(), Some(retire_at));
            assert!(!result.failure.as_ref().unwrap().retryable);
            result.validate().unwrap();
            assert!(logs.iter().any(|entry| matches!(
                entry.kind,
                AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::Failed,
                    recovery_generation,
                } if recovery_generation == first.recovery_generation
            )));
            assert_eq!(logs.first().unwrap().seq, 13);
            assert_eq!(retired.conversation.last_seq, logs.last().unwrap().seq);
            assert!(retired.conversation.active_turn.is_none());
        }
    }
}
