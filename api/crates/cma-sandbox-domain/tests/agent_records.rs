use std::borrow::Cow;

use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_log_records::{
    AgentLogEntry, AgentLogKind, AgentPreparationStage, CapacityFailure,
};
use cma_sandbox_domain::agent_operation::{AgentOperationIntent, AgentOperationRecord};
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::agent_preference_record::AgentPreferences;
use cma_sandbox_domain::agent_setting_record::AgentSettings;
use cma_sandbox_domain::agent_skill_records::idle;
use cma_sandbox_domain::capabilities::{RuntimeCapabilities, RuntimeCapability};
use cma_sandbox_domain::first_message::FirstMessageRecord;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use cma_sandbox_domain::queued_message::{QueuedAgentMessage, QueuedMessageState};
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::SandboxModelError;
use serde_json::{json, Value};

const NOW: &str = "2026-01-02T03:04:05Z";

fn failure(class: &str) -> TypedFailure {
    TypedFailure {
        class: class.into(),
        detail: "detail".into(),
    }
}

#[test]
fn each_preparation_stage_keeps_its_words() {
    use AgentPreparationStage::*;
    for (stage, words) in [
        (WaitForWorkspace, "waiting for the Workspace"),
        (AddWorktree, "adding the Worktree"),
        (MaterializeHome, "preparing the Agent home"),
        (InstallSkill, "installing an Agent skill"),
        (OpenConversation, "opening the Agent conversation"),
        (PublishReady, "publishing Agent readiness"),
    ] {
        assert_eq!(stage.action(), words);
    }
}

#[test]
fn only_a_failed_preparation_names_its_stage() {
    let stage = AgentPreparationStage::AddWorktree;
    let now: AgentLogKind = AgentLogKind::InitialPreparationFailed {
        stage,
        failure: failure("now"),
    };
    assert_eq!(
        now.initial_preparation_failure(),
        Some((stage, &failure("now")))
    );
    let before: AgentLogKind = AgentLogKind::Historical {
        payload: json!({}),
        preparation_failure: Some((stage, failure("before"))),
    };
    assert_eq!(
        before.initial_preparation_failure(),
        Some((stage, &failure("before")))
    );
    let capacity: AgentLogKind = AgentLogKind::LifecycleCapacityExhausted {
        failure: failure("capacity"),
    };
    let retained: AgentLogKind = AgentLogKind::Historical {
        payload: json!({"type": "work_step_failed"}),
        preparation_failure: None,
    };
    for other in [capacity, retained, AgentLogKind::Deleted] {
        assert_eq!(other.initial_preparation_failure(), None);
    }
}

/// The reader before its decisions became rules.
fn old_capacity_recovery_failure(kind: &AgentLogKind) -> Option<Cow<'_, TypedFailure>> {
    match kind {
        AgentLogKind::LifecycleCapacityExhausted { failure } => Some(Cow::Borrowed(failure)),
        AgentLogKind::Historical { payload, .. }
            if payload["type"].as_str() == Some("work_step_failed")
                && matches!(
                    payload["step"].as_str(),
                    Some("publish_connection" | "dispatch_first_message")
                ) =>
        {
            serde_json::from_value(payload["failure"].clone())
                .ok()
                .map(Cow::Owned)
        }
        _ => kind
            .initial_preparation_failure()
            .map(|(_, failure)| Cow::Borrowed(failure)),
    }
}

#[test]
fn a_capacity_recovery_starts_from_the_same_failure() {
    let stage = AgentPreparationStage::OpenConversation;
    let mut kinds: Vec<AgentLogKind> = vec![
        AgentLogKind::LifecycleCapacityExhausted {
            failure: failure("capacity"),
        },
        AgentLogKind::InitialPreparationFailed {
            stage,
            failure: failure("now"),
        },
        AgentLogKind::Deleted,
        AgentLogKind::Historical {
            payload: json!("text"),
            preparation_failure: None,
        },
        AgentLogKind::Historical {
            payload: Value::Null,
            preparation_failure: None,
        },
    ];
    let events = [
        json!("work_step_failed"),
        json!("work_step_failed "),
        json!("other"),
        json!(1),
        Value::Null,
    ];
    let steps = [
        json!("publish_connection"),
        json!("dispatch_first_message"),
        json!("install_skill"),
        json!(["publish_connection"]),
        Value::Null,
    ];
    let failures = [
        json!(failure("retained")),
        json!({"class": "only"}),
        json!("text"),
        Value::Null,
    ];
    for event in &events {
        for step in &steps {
            for kept in &failures {
                for before in [None, Some((stage, failure("before")))] {
                    kinds.push(AgentLogKind::Historical {
                        payload: json!({"type": event, "step": step, "failure": kept}),
                        preparation_failure: before,
                    });
                }
            }
        }
    }
    let mut found = 0;
    for kind in &kinds {
        let expected = old_capacity_recovery_failure(kind);
        assert_eq!(kind.capacity_recovery_failure(), expected, "{kind:?}");
        found += usize::from(expected.is_some());
    }
    assert_eq!((kinds.len(), found), (205, 98));
    // An unreadable retained failure is not replaced by the one of an earlier preparation.
    let unreadable: AgentLogKind = AgentLogKind::Historical {
        payload: json!({"type": "work_step_failed", "step": "publish_connection"}),
        preparation_failure: Some((stage, failure("before"))),
    };
    assert_eq!(unreadable.capacity_recovery_failure(), None);
    assert_eq!(
        unreadable.capacity_failure(Some("work_step_failed"), Some("publish_connection")),
        CapacityFailure::RetainedStep
    );
}

#[test]
fn only_the_first_row_of_a_turn_names_its_command() {
    let row = |sequence: u64, turn: u64, origin: Option<&str>| AgentLogEntry {
        agent_id: serde_json::from_value(json!("agent")).unwrap(),
        seq: sequence,
        appended_at: NOW.into(),
        kind: AgentLogKind::TurnStarted {
            turn_sequence: turn,
            model: None,
            origin_key: origin.map(str::to_owned),
        },
    };
    for (origin, command) in [
        (Some("command:abc"), Some("abc")),
        (Some("command:"), Some("")),
        (Some("command:é"), Some("é")),
        (Some("command:command:x"), Some("command:x")),
        (Some("command"), None),
        (Some("Command:abc"), None),
        (Some(" command:abc"), None),
        (Some("trigger:abc"), None),
        (Some(""), None),
        (None, None),
    ] {
        let own = row(4, 4, origin).originating_command();
        assert_eq!(own.as_ref().map(|id| id.as_str()), command, "{origin:?}");
        assert_eq!(row(5, 4, origin).originating_command(), None);
    }
    let mut other = row(4, 4, Some("command:abc"));
    other.kind = AgentLogKind::TurnCompleted { turn_sequence: 4 };
    assert_eq!(other.originating_command(), None);
}

#[test]
fn preferences_are_empty_before_their_first_revision() {
    for (title, revision) in [
        (None, 0),
        (None, 1),
        (Some("t"), 0),
        (Some(""), 0),
        (Some("t"), u64::MAX),
    ] {
        let preferences = AgentPreferences {
            title: title.map(str::to_owned),
            revision,
        };
        assert_eq!(
            preferences.is_empty(),
            preferences == AgentPreferences::default()
        );
    }
    assert!(AgentPreferences::default().is_empty());
}

#[test]
fn stored_preferences_need_a_valid_title() {
    let check = |title: Option<String>| AgentPreferences { title, revision: 1 }.validate();
    for title in [
        None,
        Some("t".into()),
        Some("é".repeat(64)),
        Some("two words".into()),
    ] {
        assert_eq!(check(title), Ok(()));
    }
    for title in ["", " t", "t ", "a\nb", "\u{7f}", &"é".repeat(65)] {
        let refused = SandboxModelError::InvalidValue {
            field: "agent.preferences.title",
        };
        assert_eq!(check(Some(title.into())), Err(refused), "{title:?}");
    }
}

#[test]
fn the_runtime_gets_the_saved_choices() {
    for (effort, sent) in [
        (ThinkingEffort::Minimal, "minimal"),
        (ThinkingEffort::Low, "low"),
        (ThinkingEffort::Medium, "medium"),
        (ThinkingEffort::High, "high"),
        (ThinkingEffort::XHigh, "xhigh"),
    ] {
        for (mode, permission) in [
            (PermissionLevel::Guarded, "guarded"),
            (PermissionLevel::Autonomous, "autonomous"),
        ] {
            for prompt in [None, Some(String::new()), Some("Be exact.".to_owned())] {
                let settings = AgentSettings {
                    model: "model-a".into(),
                    reasoning_effort: effort,
                    permission_mode: mode,
                    system_prompt: prompt.clone(),
                };
                let cma_sandbox_contract::conversation::ConversationInput::Configure {
                    model,
                    system_prompt,
                    reasoning_effort,
                    permission: granted,
                } = settings.runtime_input()
                else {
                    panic!("the settings configure the runtime");
                };
                assert_eq!((model.as_str(), system_prompt), ("model-a", prompt));
                assert_eq!(serde_json::to_value(reasoning_effort).unwrap(), json!(sent));
                assert_eq!(serde_json::to_value(granted).unwrap(), json!(permission));
            }
        }
    }
}

/// The check before it became a rule.
fn old_idle(agent: &Agent) -> bool {
    let conversation = &agent.conversation;
    agent.status == cma_sandbox_domain::status::AgentStatus::Ready
        && agent.work.is_settled()
        && agent.requested_stop_reason.is_none()
        && conversation.active_turn.is_none()
        && conversation
            .queued_messages
            .iter()
            .all(|m| m.state == QueuedMessageState::Delivered)
        && conversation
            .first_message
            .as_ref()
            .is_none_or(|m| m.is_terminal())
        && conversation
            .operation
            .as_ref()
            .is_none_or(|o| !o.blocks_dispatch())
}

#[test]
fn an_idle_agent_has_nothing_open() {
    use AgentOperationDelivery as Operation;
    use FirstMessageDelivery as First;
    use QueuedMessageState as Queued;
    let agent: Agent = serde_json::from_value(json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox",
        "owner": "owner", "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": cma_sandbox_domain::profiles::AgentProfileContent {
                isolated_agent: false, model: None, thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded, skills: vec![], system_prompt: String::new(),
            },
        },
        "status": "ready", "conversation": {"last_seq": 1},
        "work": cma_sandbox_domain::agent_work::AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "origin": {"type": "manual"}, "revision": 1,
    }))
    .unwrap();
    assert!(idle(&agent));
    let message = QueuedAgentMessage::new(1, "hello".into(), NOW.into()).unwrap();
    let queues: Vec<Vec<QueuedAgentMessage>> = [
        vec![],
        vec![Queued::Delivered],
        vec![Queued::Queued],
        vec![Queued::Delivered, Queued::DispatchFenced],
        vec![Queued::RecoveryRequired, Queued::Delivered],
        vec![Queued::Delivered, Queued::Delivered],
    ]
    .into_iter()
    .map(|states| {
        states
            .into_iter()
            .map(|state| QueuedAgentMessage {
                state,
                ..message.clone()
            })
            .collect()
    })
    .collect();
    let first = FirstMessageRecord::new("creation-1", "hello", NOW).unwrap();
    let operation =
        AgentOperationRecord::new(1, 1, 1, AgentOperationIntent::Interrupt, NOW.into()).unwrap();
    let mut firsts = vec![None];
    for state in [
        First::Queued,
        First::DispatchFenced,
        First::WriteConfirmed,
        First::ExecutionObserved,
        First::Completed,
        First::Failed,
        First::RecoveryRequired,
    ] {
        firsts.push(Some(FirstMessageRecord {
            state,
            ..first.clone()
        }));
    }
    let mut operations = vec![None];
    for state in [
        Operation::DispatchFenced,
        Operation::WriteConfirmed,
        Operation::ExecutionObserved,
        Operation::RecoveryRequired,
        Operation::RuntimeLost,
        Operation::PreWriteFailed,
    ] {
        operations.push(Some(AgentOperationRecord {
            state,
            ..operation.clone()
        }));
    }
    let statuses = [
        "starting",
        "ready",
        "working",
        "waiting_approval",
        "paused",
        "stopping",
        "stopped",
        "failed",
        "deleted",
    ];
    let (mut compared, mut open) = (0, 0);
    for status in statuses {
        for settled in [true, false] {
            for stop in [Value::Null, json!("owner")] {
                for turn in [None, Some(5)] {
                    for (queue, (first, operation)) in queues.iter().flat_map(|queue| {
                        firsts
                            .iter()
                            .flat_map(|first| {
                                operations.iter().map(move |operation| (first, operation))
                            })
                            .map(move |rest| (queue, rest))
                    }) {
                        let mut agent = agent.clone();
                        agent.status = serde_json::from_value(json!(status)).unwrap();
                        agent.requested_stop_reason = serde_json::from_value(stop.clone()).unwrap();
                        agent.conversation.active_turn = turn;
                        agent.conversation.queued_messages = queue.clone();
                        agent.conversation.first_message = first.clone();
                        agent.conversation.operation = operation.clone();
                        if !settled {
                            agent.work.cleanup_not_before = Some(NOW.into());
                        }
                        assert_eq!(idle(&agent), old_idle(&agent), "{agent:?}");
                        compared += 1;
                        open += usize::from(!idle(&agent));
                    }
                }
            }
        }
    }
    assert_eq!((compared, compared - open), (24_192, 45));
}

#[test]
fn a_request_names_its_first_missing_ability() {
    use RuntimeCapability::*;
    let all = [Conversation, Snapshot, Steer, Interrupt, Usage, Resources];
    for bits in 0..64u8 {
        let offered = RuntimeCapabilities::new(
            all.into_iter()
                .filter(|ability| bits >> (*ability as u8) & 1 == 1),
        );
        let advertised: Vec<_> = offered.iter().collect();
        for ability in all {
            assert_eq!(offered.supports(ability), bits >> (ability as u8) & 1 == 1);
        }
        for first in all {
            for second in all {
                let expected = [first, second]
                    .into_iter()
                    .find(|ability| !offered.supports(*ability));
                assert_eq!(
                    cma_sandbox_domain::capabilities::first_missing(&advertised, &[first, second]),
                    expected,
                );
                assert_eq!(
                    offered.require([first, second]),
                    expected.map_or(Ok(()), Err)
                );
            }
        }
        assert_eq!(offered.require([]), Ok(()));
        assert!(offered.iter().is_sorted());
    }
    let offered = RuntimeCapabilities::new([Conversation]);
    let required = [Conversation, Snapshot].into_iter().chain(
        std::iter::once_with(|| panic!("read a requirement after the first missing capability")),
    );
    assert_eq!(offered.require(required), Err(Snapshot));
}
