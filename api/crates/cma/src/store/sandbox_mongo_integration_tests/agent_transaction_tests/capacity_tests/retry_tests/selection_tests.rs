use super::*;
use layer2_core::sandbox::store::{
    agent_cleanup_capacity_retry_hint, plan_agent_cleanup_capacity_retry,
    plan_agent_marked_cleanup_capacity_retry, validate_agent_cleanup_capacity_log,
    AGENT_LOG_CAPACITY_FAILURE, NORMAL_AGENT_LOG_ENTRIES,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    AgentEffect,
};

fn cleanup_candidate(kind: MajorOpKind, completed: &[AgentEffect]) -> Agent {
    let mut agent = conversation_agent_for_rules("agt_cleanup_retry_capacity");
    agent.status = match kind {
        MajorOpKind::StopAgent => {
            agent.requested_stop_reason = Some(AgentStopReason::Owner);
            AgentStatus::Stopping
        }
        MajorOpKind::DeleteAgent => {
            agent.stop_reason = Some(AgentStopReason::Owner);
            agent.stopped_at = Some(NOW.into());
            AgentStatus::Deleting
        }
        _ => unreachable!("fixture requires an admitted cleanup operation"),
    };
    let claimed_at = i64::try_from(seconds_from_rfc3339(MINUTE).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "cleanup-capacity".into(),
        kind,
        "worker".into(),
        claimed_at,
    )
    .unwrap();
    agent.work.receipts.extend(completed.iter().map(|effect| {
        AgentWorkReceipt {
            effect: *effect,
            operation_id: lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key(match effect {
                    AgentEffect::CloseProcess => "stop_agent",
                    AgentEffect::RemoveHome => "remove_home",
                    AgentEffect::RemoveWorktree => "remove_worktree",
                    _ => unreachable!("fixture requires a cleanup effect"),
                })
                .to_string(),
            request_sha256: "a".repeat(64),
            completed_at: NOW.into(),
        }
    }));
    agent.hydrate_operation_lease(Some(lease));
    agent.work.ready_at = MINUTE.into();
    agent.conversation.last_seq = NORMAL_AGENT_LOG_ENTRIES;
    agent
}

fn retained_capacity_marker(agent: &mut Agent) -> AgentLogEntry {
    agent.conversation.last_seq += 1;
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::LifecycleCapacityExhausted {
            failure: TypedFailure {
                class: AGENT_LOG_CAPACITY_FAILURE.into(),
                detail: "Cleanup publication reached the normal Agent history limit. The original cleanup request remains pending; no process or filesystem effect is claimed complete. Inspect runtime access and retained recovery evidence. Further retries retain timing and attempt counts without appending duplicate capacity diagnostics.".into(),
            },
        },
    }
}

fn selected(
    agent: &Agent,
    tail: Option<&AgentLogEntry>,
) -> Result<Option<AgentWorkMutation>, SandboxStoreError> {
    plan_agent_marked_cleanup_capacity_retry(
        agent,
        tail,
        "worker",
        agent.operation_lease().unwrap().op_fence,
        MINUTE,
        TWO_MINUTES,
    )
}

#[test]
fn marked_selection_matches_known_abort_settlement_with_cleanup_effect_evidence() {
    use AgentEffect::{CloseProcess, RemoveHome, RemoveWorktree};
    for (kind, completed) in [
        (MajorOpKind::StopAgent, &[][..]),
        (MajorOpKind::StopAgent, &[CloseProcess][..]),
        (MajorOpKind::DeleteAgent, &[][..]),
        (MajorOpKind::DeleteAgent, &[CloseProcess][..]),
        (MajorOpKind::DeleteAgent, &[CloseProcess, RemoveHome][..]),
        (
            MajorOpKind::DeleteAgent,
            &[CloseProcess, RemoveHome, RemoveWorktree][..],
        ),
    ] {
        let mut current = cleanup_candidate(kind, completed);
        assert!(!agent_cleanup_capacity_retry_hint(&current));
        assert!(selected(&current, None).unwrap().is_none());
        let tail = retained_capacity_marker(&mut current);
        assert!(agent_cleanup_capacity_retry_hint(&current));
        let direct = selected(&current, Some(&tail)).unwrap().unwrap();
        let control = plan_agent_cleanup_capacity_retry(
            &current,
            Some(&tail),
            "worker",
            current.operation_lease().unwrap().op_fence,
            MINUTE,
            TWO_MINUTES,
        )
        .unwrap();
        assert_eq!(direct.agent, control.agent);
        assert_eq!(direct.agent_logs, control.agent_logs);
        assert_eq!(
            direct.expected_agent_revision,
            control.expected_agent_revision
        );
        assert!(direct.agent_logs.is_empty());
        assert_eq!(direct.agent.work.attempts, current.work.attempts + 1);
        assert_eq!(
            direct.agent.conversation.last_seq,
            current.conversation.last_seq
        );
        assert_eq!(direct.agent.status, current.status);
        assert_eq!(direct.agent.operation_lease(), current.operation_lease());
        assert_eq!(direct.agent.work.receipts, current.work.receipts);
        assert_eq!(direct.agent.work.cleanup_debt, current.work.cleanup_debt);
        assert_eq!(direct.agent.work.ready_at, TWO_MINUTES);
        validate_agent_cleanup_capacity_log(&current, &direct, Some(&tail)).unwrap();
    }
}

#[test]
fn selection_requires_the_exact_marker_and_an_exhausted_entry_head() {
    let mut current = cleanup_candidate(MajorOpKind::StopAgent, &[]);
    let tail = retained_capacity_marker(&mut current);
    assert!(selected(&current, None).unwrap().is_none());
    for variant in 0..8 {
        let mut agent = current.clone();
        let mut last = tail.clone();
        match variant {
            0 => {
                agent.conversation.last_seq = NORMAL_AGENT_LOG_ENTRIES;
                last.seq = NORMAL_AGENT_LOG_ENTRIES;
            }
            1 => {
                agent.conversation.last_seq = 30;
                last.seq = 30;
            } // byte-only capacity is unchanged
            2 => last.agent_id = AgentId("agt_other".into()),
            3 => last.seq -= 1,
            4 => {
                agent.status = AgentStatus::Ready;
                agent.hydrate_operation_lease(None);
            }
            5 => {
                agent.requested_stop_reason = None;
                let incumbent = agent.operation_lease().unwrap();
                let changed = ActiveOpLease::successor(
                    Some(incumbent),
                    "wrong-operation".into(),
                    MajorOpKind::DeleteAgent,
                    incumbent.owner_member.clone(),
                    i64::try_from(seconds_from_rfc3339(MINUTE).unwrap()).unwrap() * 1_000,
                )
                .unwrap();
                agent.hydrate_operation_lease(Some(changed));
            }
            6 => {
                let AgentLogKind::LifecycleCapacityExhausted { failure } = &last.kind else {
                    panic!("expected the capacity diagnostic");
                };
                last.kind = AgentLogKind::InitialPreparationFailed {
                    stage: layer2_core::sandbox::AgentPreparationStage::MaterializeHome,
                    failure: failure.clone(),
                };
            }
            _ => {
                let AgentLogKind::LifecycleCapacityExhausted { failure } = &mut last.kind else {
                    panic!("expected the capacity diagnostic");
                };
                failure.detail.push('!');
            }
        }
        assert!(
            selected(&agent, Some(&last)).unwrap().is_none(),
            "variant {variant}"
        );
    }
    let fence = current.operation_lease().unwrap().op_fence;
    for (holder, fence, at, due) in [
        ("other", fence, MINUTE, TWO_MINUTES),
        ("worker", fence + 1, MINUTE, TWO_MINUTES),
        ("worker", fence, TWO_MINUTES, "2026-09-05T00:03:00Z"),
    ] {
        assert!(matches!(
            plan_agent_marked_cleanup_capacity_retry(&current, Some(&tail), holder, fence, at, due),
            Err(SandboxStoreError::Conflict)
        ));
    }
}
