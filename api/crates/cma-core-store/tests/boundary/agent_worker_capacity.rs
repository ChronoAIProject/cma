use cma_core_store::{
    agent_log_segments::writer_plan::AppendCapacity,
    agent_worker_capacity::{
        capacity_failure_evidence_matches, publication_capacity, stop_can_use_delete_reserve,
    },
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::{agent_cleanup_capacity_retry, AgentWorkMutation},
    Agent, AgentCleanupDebt, AgentEffect, AgentLogKind, AgentOrigin, AgentPreparationStage,
    AgentSkillInstallStatus, AgentSkillInstallation, AgentStatus, AgentStopReason,
    AgentWorkReceipt, FirstMessageDelivery, SandboxEventKind, TypedFailure,
};

const BEFORE: &str = "2026-09-05T00:30:01Z";
const AT: &str = "2026-09-05T00:31:00Z";

fn stored(status: AgentStatus, kind: MajorOpKind) -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = status;
    agent.conversation.conversation_id = Some("conversation".into());
    agent.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "operation".into(),
        kind,
        "worker".into(),
        1_000,
    ));
    assert!(agent.operation_lease().is_some());
    agent
}

pub(super) fn publish(current: &Agent, next: Agent, logs: Vec<AgentLogKind>) -> AgentWorkMutation {
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_lease().unwrap().op_fence,
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: logs,
    }
}

pub(super) fn stopped() -> (Agent, AgentWorkMutation) {
    let mut current = stored(AgentStatus::Stopping, MajorOpKind::StopAgent);
    current.requested_stop_reason = Some(AgentStopReason::Owner);
    let mut next = current.clone();
    next.work.settle(AT.into());
    next.hydrate_operation_lease(None);
    next.status = AgentStatus::Stopped;
    next.requested_stop_reason = None;
    next.stop_reason = Some(AgentStopReason::Owner);
    next.stopped_at = Some(AT.into());
    next.updated_at = AT.into();
    let mutation = publish(
        &current,
        next,
        vec![AgentLogKind::Stopped {
            reason: "owner".into(),
        }],
    );
    (current, mutation)
}

fn deleted() -> (Agent, AgentWorkMutation) {
    let current = stored(AgentStatus::Deleting, MajorOpKind::DeleteAgent);
    let mut next = current.clone();
    next.work.settle(AT.into());
    next.hydrate_operation_lease(None);
    next.status = AgentStatus::Deleted;
    next.deleted_at = Some(AT.into());
    next.updated_at = AT.into();
    let mutation = publish(&current, next, vec![AgentLogKind::Deleted]);
    (current, mutation)
}

fn receipt(effect: AgentEffect, completed_at: &str) -> AgentWorkReceipt {
    AgentWorkReceipt {
        effect,
        operation_id: "effect".into(),
        request_sha256: "a".repeat(64),
        completed_at: completed_at.into(),
    }
}

fn cleanup(current: &Agent, effect: AgentEffect) -> AgentWorkMutation {
    let mut next = current.clone();
    next.updated_at = AT.into();
    next.work.receipts.push(receipt(effect, AT));
    publish(current, next, vec![])
}

fn changed(
    base: &AgentWorkMutation,
    edit: impl FnOnce(&mut AgentWorkMutation),
) -> AgentWorkMutation {
    let mut mutation = base.clone();
    edit(&mut mutation);
    mutation
}

#[test]
fn stop_completion_uses_its_reserve_under_its_own_fence() {
    let (current, mutation) = stopped();
    assert_eq!(
        publication_capacity(&current, &mutation),
        AppendCapacity::StopOrFailure
    );
    let interrupted = changed(&mutation, |next| {
        next.agent_logs = vec![
            AgentLogKind::TurnInterrupted { turn_sequence: 3 },
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            },
            AgentLogKind::Stopped {
                reason: "owner".into(),
            },
        ];
    });
    assert_eq!(
        publication_capacity(&current, &interrupted),
        AppendCapacity::StopOrFailure
    );
    for refused in [
        changed(&interrupted, |next| next.agent_logs.swap(0, 1)),
        changed(&interrupted, |next| {
            next.agent_logs[1] = AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Completed,
                recovery_generation: 0,
            };
        }),
        changed(&mutation, |next| next.fence += 1),
        changed(&mutation, |next| {
            next.agent.stopped_at = Some(BEFORE.into())
        }),
        changed(&mutation, |next| next.agent.updated_at = BEFORE.into()),
        changed(&mutation, |next| {
            next.agent.stop_reason = Some(AgentStopReason::Operator);
        }),
        changed(&mutation, |next| {
            next.agent.requested_stop_reason = Some(AgentStopReason::Owner);
        }),
        changed(&mutation, |next| next.agent_logs.clear()),
    ] {
        assert_eq!(
            publication_capacity(&current, &refused),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn delete_completion_uses_the_delete_reserve() {
    let (current, mutation) = deleted();
    let agent_id = current.id.clone();
    let named = changed(&mutation, |next| {
        next.sandbox_event = Some(SandboxEventKind::AgentDeleted { agent_id });
    });
    for accepted in [&mutation, &named] {
        assert_eq!(
            publication_capacity(&current, accepted),
            AppendCapacity::Delete
        );
    }
    for refused in [
        changed(&mutation, |next| next.fence += 1),
        changed(&mutation, |next| next.agent.deleted_at = None),
        changed(&mutation, |next| {
            next.agent_logs.push(AgentLogKind::Deleted);
        }),
        changed(&mutation, |next| {
            next.sandbox_event = Some(SandboxEventKind::AgentDeleted {
                agent_id: layer2_core::AgentId("agt_other".into()),
            });
        }),
    ] {
        assert_eq!(
            publication_capacity(&current, &refused),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn terminal_events_name_this_agent_and_transition() {
    let (current, mutation) = stopped();
    let event = |agent: &str, from, to| {
        changed(&mutation, |next| {
            next.sandbox_event = Some(SandboxEventKind::AgentStatusChanged {
                agent_id: layer2_core::AgentId(agent.into()),
                from,
                to,
            });
        })
    };
    assert_eq!(
        publication_capacity(
            &current,
            &event("agt_fixture", AgentStatus::Stopping, AgentStatus::Stopped)
        ),
        AppendCapacity::StopOrFailure
    );
    for refused in [
        event("agt_other", AgentStatus::Stopping, AgentStatus::Stopped),
        event("agt_fixture", AgentStatus::Working, AgentStatus::Stopped),
        event("agt_fixture", AgentStatus::Stopping, AgentStatus::Failed),
    ] {
        assert_eq!(
            publication_capacity(&current, &refused),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn startup_failure_names_only_the_reached_step() {
    let mut current = stored(AgentStatus::Starting, MajorOpKind::StartAgent);
    current.work.receipts = vec![receipt(AgentEffect::AddWorktree, BEFORE)];
    let failure = TypedFailure {
        class: "startup_failed".into(),
        detail: "home unavailable".into(),
    };
    let failed = |current: &Agent, stage| {
        let mut next = current.clone();
        next.work.settle(AT.into());
        next.hydrate_operation_lease(None);
        next.status = AgentStatus::Failed;
        next.failure = Some(failure.clone());
        next.updated_at = AT.into();
        publish(
            current,
            next,
            vec![AgentLogKind::InitialPreparationFailed {
                stage,
                failure: failure.clone(),
            }],
        )
    };
    let reserve = |current: &Agent, stage| publication_capacity(current, &failed(current, stage));
    assert_eq!(
        reserve(&current, AgentPreparationStage::MaterializeHome),
        AppendCapacity::StopOrFailure
    );
    for stage in [
        AgentPreparationStage::AddWorktree,
        AgentPreparationStage::OpenConversation,
        AgentPreparationStage::PublishReady,
        AgentPreparationStage::InstallSkill,
        AgentPreparationStage::WaitForWorkspace,
    ] {
        assert_eq!(reserve(&current, stage), AppendCapacity::Normal);
    }

    let operation = current
        .operation_lease()
        .unwrap()
        .effect_keys("agt_fixture")
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    let mut opening = current.clone();
    opening.work.cleanup_debt = vec![AgentCleanupDebt::open(operation.clone(), "b".repeat(64))];
    assert_eq!(
        reserve(&opening, AgentPreparationStage::OpenConversation),
        AppendCapacity::StopOrFailure
    );
    assert_eq!(
        reserve(&opening, AgentPreparationStage::MaterializeHome),
        AppendCapacity::Normal
    );
    for (operation, digest) in [
        ("another-operation".to_owned(), "b".repeat(64)),
        (operation.clone(), "B".repeat(64)),
        (operation, "b".repeat(63)),
    ] {
        opening.work.cleanup_debt = vec![AgentCleanupDebt::open(operation, digest)];
        assert_eq!(
            reserve(&opening, AgentPreparationStage::OpenConversation),
            AppendCapacity::Normal
        );
    }

    let foreign = changed(
        &failed(&current, AgentPreparationStage::MaterializeHome),
        |next| next.agent.failure.as_mut().unwrap().detail = "other".into(),
    );
    assert_eq!(
        publication_capacity(&current, &foreign),
        AppendCapacity::Normal
    );
}

#[test]
fn a_turn_may_end_on_the_exact_capacity_failure() {
    let current = stored(AgentStatus::Working, MajorOpKind::Turn);
    let failure = TypedFailure {
        class: "agent_log_capacity_exceeded".into(),
        detail: "history limit".into(),
    };
    let mut next = current.clone();
    next.work.settle(AT.into());
    next.hydrate_operation_lease(None);
    next.status = AgentStatus::Failed;
    next.failure = Some(failure.clone());
    next.updated_at = AT.into();
    let mutation = publish(
        &current,
        next,
        vec![AgentLogKind::LifecycleCapacityExhausted { failure }],
    );
    assert_eq!(
        publication_capacity(&current, &mutation),
        AppendCapacity::StopOrFailure
    );
    let turn = Some(MajorOpKind::Turn);
    assert!(capacity_failure_evidence_matches(&current, &mutation, turn));
    assert!(!capacity_failure_evidence_matches(
        &current, &mutation, None
    ));
    assert!(!capacity_failure_evidence_matches(
        &current,
        &mutation,
        Some(MajorOpKind::StartAgent)
    ));

    let mut stopping = current.clone();
    stopping.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(!capacity_failure_evidence_matches(
        &stopping, &mutation, turn
    ));
    let renamed = changed(&mutation, |next| {
        let failure = TypedFailure {
            class: "agent_runtime_unavailable".into(),
            detail: "history limit".into(),
        };
        next.agent.failure = Some(failure.clone());
        next.agent_logs = vec![AgentLogKind::LifecycleCapacityExhausted { failure }];
    });
    assert!(!capacity_failure_evidence_matches(&current, &renamed, turn));
    let unsettled = changed(&mutation, |next| {
        next.agent
            .work
            .cleanup_debt
            .push(AgentCleanupDebt::open("effect".into(), "a".repeat(64)));
    });
    assert!(!capacity_failure_evidence_matches(
        &current, &unsettled, turn
    ));
}

fn installation(status: AgentSkillInstallStatus) -> AgentSkillInstallation {
    let reference = serde_json::from_value(serde_json::json!({
        "source": "ornn", "id": "skill", "version": "1.0"
    }))
    .unwrap();
    AgentSkillInstallation {
        status,
        ..AgentSkillInstallation::new(reference)
    }
}

#[test]
fn settled_work_has_nothing_left_to_do() {
    let current = stored(AgentStatus::Working, MajorOpKind::Turn);
    let failure = TypedFailure {
        class: "agent_log_capacity_exceeded".into(),
        detail: "history limit".into(),
    };
    let mut next = current.clone();
    next.work.settle(AT.into());
    next.hydrate_operation_lease(None);
    next.status = AgentStatus::Failed;
    next.failure = Some(failure.clone());
    next.updated_at = AT.into();
    let mutation = publish(
        &current,
        next,
        vec![AgentLogKind::LifecycleCapacityExhausted { failure }],
    );
    use AgentSkillInstallStatus::*;
    let edits: [(bool, fn(&mut Agent)); 8] = [
        (true, |_| {}),
        (true, |next| {
            next.work.live_skills = vec![installation(Installed)]
        }),
        (true, |next| {
            next.work.live_skills = vec![installation(Failed)]
        }),
        (true, |next| {
            next.work.live_skills = vec![installation(Pending), installation(Installed)];
        }),
        (false, |next| {
            next.work.live_skills = vec![installation(Installed), installation(Pending)];
        }),
        (false, |next| {
            next.work.cleanup_debt = vec![AgentCleanupDebt::open("effect".into(), "a".repeat(64))];
        }),
        (false, |next| next.work.cleanup_not_before = Some(AT.into())),
        (false, |next| {
            let held = stored(AgentStatus::Working, MajorOpKind::Turn);
            next.hydrate_operation_lease(held.operation_lease().cloned());
        }),
    ];
    for (index, (settled, edit)) in edits.into_iter().enumerate() {
        let mutation = changed(&mutation, |next| edit(&mut next.agent));
        assert_eq!(mutation.agent.work.is_settled(), settled, "case {index}");
        let accepted =
            capacity_failure_evidence_matches(&current, &mutation, Some(MajorOpKind::Turn));
        assert_eq!(accepted, settled, "case {index}");
    }
}

#[test]
fn an_untouched_reservation_has_no_effect_at_all() {
    let mut fresh = stored(AgentStatus::Starting, MajorOpKind::StartAgent);
    let retained = fresh.clone();
    fresh.origin = AgentOrigin::Lifecycle {
        operation_id: "launch".into(),
    };
    fresh.work.receipts.clear();
    fresh.work.cleanup_debt.clear();
    fresh.work.resolved_skills = None;
    fresh.work.warm_conversation_id = None;
    fresh.work.live_skills.clear();
    fresh.work.original_open = None;
    fresh.conversation.conversation_id = None;
    fresh.conversation.runtime_generation = None;
    fresh.conversation.active_turn = None;
    fresh.conversation.operation = None;
    fresh.conversation.queued_messages.clear();
    fresh.ready_at = None;
    let edits: [(bool, fn(&mut Agent)); 10] = [
        (true, |_| {}),
        (false, |agent| agent.origin = AgentOrigin::Manual),
        (false, |agent| {
            agent.work.receipts = vec![receipt(AgentEffect::AddWorktree, BEFORE)];
        }),
        (false, |agent| {
            agent.work.cleanup_debt = vec![AgentCleanupDebt::open("effect".into(), "a".repeat(64))];
        }),
        (false, |agent| agent.work.resolved_skills = Some(vec![])),
        (false, |agent| {
            agent.work.warm_conversation_id = Some("warm".into())
        }),
        (false, |agent| {
            agent.work.live_skills = vec![installation(AgentSkillInstallStatus::Installed)];
        }),
        (false, |agent| {
            agent.conversation.conversation_id = Some("thread".into())
        }),
        (false, |agent| agent.conversation.active_turn = Some(1)),
        (false, |agent| agent.ready_at = Some(BEFORE.into())),
    ];
    let reserve = |current: &Agent| {
        let failure = TypedFailure {
            class: "startup_failed".into(),
            detail: "no workspace".into(),
        };
        let mut next = current.clone();
        next.work.settle(AT.into());
        next.hydrate_operation_lease(None);
        next.status = AgentStatus::Failed;
        next.failure = Some(failure.clone());
        next.updated_at = AT.into();
        let stage = AgentPreparationStage::WaitForWorkspace;
        let logs = vec![AgentLogKind::InitialPreparationFailed { stage, failure }];
        publication_capacity(current, &publish(current, next, logs))
    };
    for (index, (untouched, edit)) in edits.into_iter().enumerate() {
        let mut current = fresh.clone();
        edit(&mut current);
        assert_eq!(current.has_no_runtime_effects(), untouched, "case {index}");
        let expected = if untouched {
            AppendCapacity::StopOrFailure
        } else {
            AppendCapacity::Normal
        };
        assert_eq!(reserve(&current), expected, "case {index}");
    }
    let mut generation = fresh.clone();
    generation.conversation.runtime_generation = Some(1);
    assert!(!generation.has_no_runtime_effects());
    assert_eq!(reserve(&generation), AppendCapacity::Normal);
    assert!(!retained.has_no_runtime_effects());
    assert_eq!(reserve(&retained), AppendCapacity::Normal);
}

#[test]
fn a_cleanup_step_adds_one_new_receipt() {
    let mut current = stored(AgentStatus::Deleting, MajorOpKind::DeleteAgent);
    current.work.receipts = vec![receipt(AgentEffect::CloseProcess, BEFORE)];
    for effect in [AgentEffect::RemoveHome, AgentEffect::RemoveWorktree] {
        assert_eq!(
            publication_capacity(&current, &cleanup(&current, effect)),
            AppendCapacity::Delete
        );
    }
    let mutation = cleanup(&current, AgentEffect::RemoveHome);
    for refused in [
        cleanup(&current, AgentEffect::CloseProcess),
        cleanup(&current, AgentEffect::MaterializeHome),
        changed(&mutation, |next| {
            next.agent
                .work
                .receipts
                .push(receipt(AgentEffect::RemoveWorktree, AT));
        }),
        changed(&mutation, |next| {
            next.agent.work.receipts[0].request_sha256 = "b".repeat(64);
        }),
        changed(&mutation, |next| {
            next.agent.work.receipts[1].completed_at = BEFORE.into();
        }),
        changed(&mutation, |next| {
            next.agent_logs = vec![AgentLogKind::ConversationGap { frames: 1 }];
        }),
    ] {
        assert_eq!(
            publication_capacity(&current, &refused),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn a_cleanup_step_keeps_its_custody() {
    let mut current = stored(AgentStatus::Stopping, MajorOpKind::StopAgent);
    current.requested_stop_reason = Some(AgentStopReason::Owner);
    let mutation = cleanup(&current, AgentEffect::CloseProcess);
    assert_eq!(
        publication_capacity(&current, &mutation),
        AppendCapacity::StopOrFailure
    );
    let renewed = current.operation_lease().unwrap().renew(2_000);
    assert!(renewed.is_some());
    for refused in [
        cleanup(&current, AgentEffect::RemoveHome),
        changed(&mutation, |next| next.holder = "another".into()),
        changed(&mutation, |next| next.fence += 1),
        changed(&mutation, |next| next.agent.hydrate_operation_lease(None)),
        changed(&mutation, |next| {
            next.agent.hydrate_operation_lease(renewed)
        }),
        changed(&mutation, |next| next.agent.requested_stop_reason = None),
        changed(&mutation, |next| next.agent.updated_at = BEFORE.into()),
    ] {
        assert_eq!(
            publication_capacity(&current, &refused),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn only_a_requested_stop_crosses_its_ceiling() {
    let (current, mutation) = stopped();
    assert!(stop_can_use_delete_reserve(&current, &mutation));
    assert!(stop_can_use_delete_reserve(
        &current,
        &cleanup(&current, AgentEffect::CloseProcess)
    ));
    let mut retry = publish(&current, current.clone(), vec![]);
    retry.agent.work.attempts += 1;
    assert!(stop_can_use_delete_reserve(&current, &retry));
    assert_eq!(
        publication_capacity(&current, &retry),
        AppendCapacity::StopOrFailure
    );

    let mut unrequested = current.clone();
    unrequested.requested_stop_reason = None;
    assert!(!stop_can_use_delete_reserve(&unrequested, &mutation));
    assert!(!stop_can_use_delete_reserve(
        &current,
        &changed(&mutation, |next| next.fence += 1)
    ));
    let (deleting, completion) = deleted();
    assert!(!stop_can_use_delete_reserve(&deleting, &completion));
}

#[test]
fn an_empty_retry_keeps_its_operation_and_counts_once() {
    use MajorOpKind::*;
    for (kind, status, reserve) in [
        (StartAgent, AgentStatus::Starting, AppendCapacity::Delete),
        (
            StopAgent,
            AgentStatus::Stopping,
            AppendCapacity::StopOrFailure,
        ),
        (DeleteAgent, AgentStatus::Deleting, AppendCapacity::Delete),
        (Turn, AgentStatus::Working, AppendCapacity::Normal),
        (
            RestartAgent,
            AgentStatus::Restarting,
            AppendCapacity::Normal,
        ),
    ] {
        let mut current = stored(status, kind);
        current.work.attempts = 4;
        let mut retry = publish(&current, current.clone(), vec![]);
        retry.agent.work.attempts = 5;
        let edits: [(bool, fn(&mut AgentWorkMutation)); 7] = [
            (true, |_| {}),
            (false, |next| next.agent.work.attempts = 4),
            (false, |next| next.agent.work.attempts = 6),
            (false, |next| next.agent.status = AgentStatus::Failed),
            (false, |next| next.agent.hydrate_operation_lease(None)),
            (false, |next| {
                let mut lease = next.agent.operation_lease().unwrap().clone();
                lease.lease_until_ms += 1;
                next.agent.hydrate_operation_lease(Some(lease));
            }),
            (false, |next| {
                next.agent_logs = vec![AgentLogKind::ConversationGap { frames: 1 }];
            }),
        ];
        for (index, (counts, edit)) in edits.into_iter().enumerate() {
            let mutation = changed(&retry, edit);
            let lifecycle = !matches!(kind, Turn | RestartAgent);
            assert_eq!(
                agent_cleanup_capacity_retry(&current, &mutation),
                counts && lifecycle,
                "{kind:?} case {index}"
            );
            let expected = if counts {
                reserve
            } else {
                AppendCapacity::Normal
            };
            assert_eq!(
                publication_capacity(&current, &mutation),
                expected,
                "{kind:?} case {index}"
            );
        }
        // The counter stops at its largest value and the retry stays the same decision.
        current.work.attempts = u32::MAX;
        let last = publish(&current, current.clone(), vec![]);
        assert_eq!(publication_capacity(&current, &last), reserve);
    }
}

#[test]
fn ordinary_publications_keep_the_normal_budget() {
    let current = stored(AgentStatus::Ready, MajorOpKind::Turn);
    let mut next = current.clone();
    next.updated_at = AT.into();
    for logs in [
        vec![],
        vec![AgentLogKind::ConversationGap { frames: 1 }],
        vec![AgentLogKind::Stopped {
            reason: "owner".into(),
        }],
        vec![AgentLogKind::Deleted],
    ] {
        let mutation = publish(&current, next.clone(), logs);
        assert_eq!(
            publication_capacity(&current, &mutation),
            AppendCapacity::Normal
        );
        assert!(!stop_can_use_delete_reserve(&current, &mutation));
    }
}

#[test]
fn every_layer_2_value_keeps_its_name() {
    use cma_core_store::agent_worker_capacity::{
        first_delivery,
        rules::{CapacityEffect, CapacitySkill, CapacityStage},
    };
    use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as Delivery;

    for (stored, named) in [
        (AgentEffect::AddWorktree, CapacityEffect::AddWorktree),
        (
            AgentEffect::MaterializeHome,
            CapacityEffect::MaterializeHome,
        ),
        (
            AgentEffect::OpenConversation,
            CapacityEffect::OpenConversation,
        ),
        (AgentEffect::CloseProcess, CapacityEffect::CloseProcess),
        (AgentEffect::RemoveHome, CapacityEffect::RemoveHome),
        (AgentEffect::RemoveWorktree, CapacityEffect::RemoveWorktree),
    ] {
        assert_eq!(CapacityEffect::from(stored), named);
    }
    for (stored, named) in [
        (
            AgentPreparationStage::WaitForWorkspace,
            CapacityStage::WaitForWorkspace,
        ),
        (
            AgentPreparationStage::AddWorktree,
            CapacityStage::AddWorktree,
        ),
        (
            AgentPreparationStage::MaterializeHome,
            CapacityStage::MaterializeHome,
        ),
        (
            AgentPreparationStage::InstallSkill,
            CapacityStage::InstallSkill,
        ),
        (
            AgentPreparationStage::OpenConversation,
            CapacityStage::OpenConversation,
        ),
        (
            AgentPreparationStage::PublishReady,
            CapacityStage::PublishReady,
        ),
    ] {
        assert_eq!(CapacityStage::from(stored), named);
    }
    for (stored, named) in [
        (AgentSkillInstallStatus::Pending, CapacitySkill::Pending),
        (AgentSkillInstallStatus::Installed, CapacitySkill::Installed),
        (AgentSkillInstallStatus::Failed, CapacitySkill::Failed),
    ] {
        assert_eq!(CapacitySkill::from(stored), named);
    }
    for (stored, named) in [
        (FirstMessageDelivery::Queued, Delivery::Queued),
        (
            FirstMessageDelivery::DispatchFenced,
            Delivery::DispatchFenced,
        ),
        (
            FirstMessageDelivery::WriteConfirmed,
            Delivery::WriteConfirmed,
        ),
        (
            FirstMessageDelivery::ExecutionObserved,
            Delivery::ExecutionObserved,
        ),
        (FirstMessageDelivery::Completed, Delivery::Completed),
        (FirstMessageDelivery::Failed, Delivery::Failed),
        (
            FirstMessageDelivery::RecoveryRequired,
            Delivery::RecoveryRequired,
        ),
    ] {
        assert_eq!(first_delivery(stored), named);
    }
}

#[test]
fn each_read_entry_keeps_its_evidence() {
    use cma_core_store::agent_worker_capacity::rules::{CapacityEvent, CapacityLog};

    let named = |entry: &AgentLogKind| format!("{:?}", CapacityLog::from(entry));
    let reported = "CapacityFailure { class: \"class\", detail: \"detail\" }";
    let prepared = format!("PreparationFailed {{ stage: InstallSkill, failure: {reported} }}");
    let exhausted = format!("CapacityExhausted {{ failure: {reported} }}");
    // The values are those of the samples. Every other entry has no evidence.
    super::agent_log_events::assert_names(
        named,
        &[
            ("InitialPreparationFailed", &prepared),
            ("LifecycleCapacityExhausted", &exhausted),
            ("TurnInterrupted", "TurnInterrupted"),
            (
                "FirstMessageChanged",
                "FirstMessageChanged { state: Queued }",
            ),
            ("Stopped", "Stopped { reason: \"reason\" }"),
            ("Deleted", "Deleted"),
        ],
        "Other",
    );
    let named = |event: Option<&SandboxEventKind>| format!("{:?}", CapacityEvent::from(event));
    assert_eq!(named(None), "Absent");
    for (name, event) in super::sandbox_events::every_event() {
        let expected = match name {
            "AgentStatusChanged" => {
                "StatusChanged { agent: \"agent\", from: Stopping, to: Stopped }"
            }
            "AgentDeleted" => "Deleted { agent: \"agent\" }",
            _ => "Other",
        };
        assert_eq!(named(Some(&event)), expected, "{name}");
    }
}
