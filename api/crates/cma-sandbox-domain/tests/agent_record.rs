use cma_runtime_wire::prompt_identity::PromptIdentity;
use cma_sandbox_domain::agent::admission::{
    queue_in_order, retained_timeout, startup_prerequisites, timeout_blocks_purge, TimeoutCheck,
    WorktreeAssignment,
};
use cma_sandbox_domain::agent::lifecycle::{
    counter_unset, interrupted_turn, open_process_operation, stop_fails_skill,
};
use cma_sandbox_domain::agent::selection::{
    context_awaits_replay, effective_prompt, named_model, settings_await_replay,
};
use cma_sandbox_domain::agent::{Agent, AgentOrigin, ConversationState};
use cma_sandbox_domain::agent_log_records::AgentLogKind;
use cma_sandbox_domain::agent_operation::{
    AgentOperationDelivery, AgentOperationIntent, AgentOperationKind, AgentOperationRecord,
};
use cma_sandbox_domain::agent_setting_record::AgentSettings;
use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;
use cma_sandbox_domain::agent_work::{
    AgentCleanupDebt, AgentEffect, AgentWorkReceipt, AgentWorkState,
};
use cma_sandbox_domain::capabilities::{RuntimeCapabilities, RuntimeCapability};
use cma_sandbox_domain::first_message::{FirstMessageDelivery, FirstMessageRecord};
use cma_sandbox_domain::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, SkillRef, SkillSource,
    ThinkingEffort,
};
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use cma_sandbox_domain::store::AgentStopReason;
use cma_sandbox_domain::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::worktree::Worktree;
use cma_sandbox_domain::SandboxModelError;
use cma_types::ids::AgentCommandId;
use cma_types::{AgentId, AgentProfileId, SandboxId, SkillId, SubjectId, WorkspaceId, WorktreeId};

const NOW: &str = "2026-01-02T03:04:05Z";
type Change<T> = (&'static str, fn(&mut T));

fn worktree(status: WorktreeStatus) -> Worktree {
    Worktree {
        id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        name: "main".into(),
        path: "/home/cma/worktrees/main".into(),
        branch: "main".into(),
        base_commit: "b".repeat(40),
        status,
        agent_id: Some(AgentId("agent".into())),
        revision: 1,
    }
}

/// An Agent as the owner admits it.
fn new_agent() -> Agent {
    Agent {
        id: AgentId("agent".into()),
        worktree_id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        creation_key: "creation-1".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("profile".into()),
            revision: 1,
            digest: "c".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: "Be exact.".into(),
            },
        },
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status: AgentStatus::Starting,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 1,
            first_message: None,
            active_turn: None,
            turn_timeout: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: None,
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

/// An Agent with an open conversation.
fn ready_agent() -> Agent {
    let mut agent = new_agent();
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(2);
    agent.conversation.last_seq = 9;
    agent
}

fn message(sequence: u64) -> QueuedAgentMessage {
    QueuedAgentMessage::new(sequence, "hello".into(), NOW.into()).unwrap()
}

fn timeout(agent: &Agent) -> TurnTimeout {
    TurnTimeout::admit_timeout(
        TurnTimeoutBinding {
            agent_id: agent.id.clone(),
            creation_key: agent.creation_key.clone(),
            creation_fingerprint: agent.creation_fingerprint.clone(),
            command_id: AgentCommandId("command".into()),
            operation_sequence: 4,
            turn_sequence: 5,
            runtime_generation: 2,
            runtime_boot: "B".repeat(32),
            conversation_id: "conversation".into(),
            prompt_id: PromptIdentity::new("conversation", 2, 5).as_str().into(),
        },
        "712993f5-ce84-4605-91f9-1f61a9b644ab".into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        3_000,
    )
    .unwrap()
}

fn settings(prompt: Option<&str>) -> AgentSettings {
    AgentSettings {
        model: "model-b".into(),
        reasoning_effort: ThinkingEffort::Low,
        permission_mode: PermissionLevel::Autonomous,
        system_prompt: prompt.map(str::to_owned),
    }
}

fn operation(sequence: u64, intent: AgentOperationIntent) -> AgentOperationRecord {
    AgentOperationRecord::new(sequence, 2, 5, intent, NOW.into()).unwrap()
}

fn update_settings() -> AgentOperationIntent {
    AgentOperationIntent::UpdateSettings {
        settings: settings(None),
        previous: None,
    }
}

fn receipt(effect: AgentEffect, id: &str) -> AgentWorkReceipt {
    AgentWorkReceipt {
        effect,
        operation_id: id.into(),
        request_sha256: "a".repeat(64),
        completed_at: NOW.into(),
    }
}

fn skill(status: AgentSkillInstallStatus) -> AgentSkillInstallation {
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("skill".into()),
        version: None,
    });
    skill.status = status;
    skill
}

fn unprepared(detail: &'static str) -> Result<(), SandboxModelError> {
    Err(SandboxModelError::Prerequisite {
        resource: "agent",
        detail,
    })
}

fn invalid(field: &'static str) -> Result<(), SandboxModelError> {
    Err(SandboxModelError::InvalidValue { field })
}

#[test]
fn an_agent_and_its_worktree_name_the_same_lineage() {
    let foreign: [Change<Worktree>; 4] = [
        ("worktree", |tree| tree.id = WorktreeId("other".into())),
        ("workspace", |tree| {
            tree.workspace_id = WorkspaceId("other".into())
        }),
        ("sandbox", |tree| {
            tree.sandbox_id = SandboxId("other".into())
        }),
        ("owner", |tree| tree.owner = SubjectId("other".into())),
    ];
    let mut tree = worktree(WorktreeStatus::Creating);
    assert_eq!(new_agent().validate_for_admission(&tree), Ok(()));
    tree.status = WorktreeStatus::Ready;
    assert_eq!(ready_agent().validate_prerequisites(&tree), Ok(()));
    for (label, change) in foreign {
        // The lineage is refused before any other fault of the Worktree.
        for status in [
            WorktreeStatus::Creating,
            WorktreeStatus::Ready,
            WorktreeStatus::Failed,
        ] {
            let mut other = worktree(status);
            change(&mut other);
            let refusal = unprepared("worktree lineage does not match");
            assert_eq!(
                new_agent().validate_for_admission(&other),
                refusal,
                "{label}"
            );
            assert_eq!(
                ready_agent().validate_prerequisites(&other),
                refusal,
                "{label}"
            );
        }
    }
}

#[test]
fn a_start_needs_a_ready_worktree_of_its_own() {
    let agent = ready_agent();
    for status in [
        WorktreeStatus::Creating,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ] {
        let mut tree = worktree(status);
        tree.agent_id = None;
        assert_eq!(
            agent.validate_prerequisites(&tree),
            unprepared("worktree is not ready")
        );
    }
    let mut tree = worktree(WorktreeStatus::Ready);
    for assigned in [None, Some(AgentId("other".into()))] {
        tree.agent_id = assigned;
        let mut unrevised = agent.clone();
        unrevised.revision = 0;
        assert_eq!(
            unrevised.validate_prerequisites(&tree),
            unprepared("worktree is already assigned")
        );
    }
    tree.agent_id = Some(agent.id.clone());
    let counters: [Change<Agent>; 2] = [
        ("revision", |agent| agent.revision = 0),
        ("fence", |agent| agent.work.next_fence = 0),
    ];
    for (label, change) in counters {
        let mut changed = agent.clone();
        change(&mut changed);
        changed.conversation.conversation_id = None;
        assert_eq!(
            changed.validate_prerequisites(&tree),
            invalid("agent.revision"),
            "{label}"
        );
    }
    let mut unopened = agent;
    unopened.conversation.conversation_id = None;
    assert_eq!(
        unopened.validate_prerequisites(&tree),
        invalid("agent.conversation")
    );
    let own = WorktreeAssignment {
        status: WorktreeStatus::Ready,
        agent: Some("agent"),
        base_commit: "",
    };
    assert_eq!(startup_prerequisites(own, "agent", 1, 1), Ok(()));
}

#[test]
fn a_new_agent_starts_without_a_past() {
    let tree = worktree(WorktreeStatus::Creating);
    let faults: [Change<Agent>; 27] = [
        ("status", |agent| agent.status = AgentStatus::Ready),
        ("revision", |agent| agent.revision = 2),
        ("no revision", |agent| agent.revision = 0),
        ("no key", |agent| agent.creation_key = " \u{3000}\n".into()),
        ("long key", |agent| agent.creation_key = "k".repeat(257)),
        ("short digest", |agent| {
            agent.creation_fingerprint = "a".repeat(63)
        }),
        ("long digest", |agent| {
            agent.creation_fingerprint = "a".repeat(65)
        }),
        ("upper digest", |agent| {
            agent.creation_fingerprint = "A".repeat(64)
        }),
        ("no hex digest", |agent| {
            agent.creation_fingerprint = "g".repeat(64)
        }),
        ("no ability", |agent| {
            agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Steer])
        }),
        ("failure", |agent| {
            agent.failure = Some(TypedFailure {
                class: "class".into(),
                detail: "detail".into(),
            })
        }),
        ("conversation", |agent| {
            agent.conversation.conversation_id = Some("c".into())
        }),
        ("generation", |agent| {
            agent.conversation.runtime_generation = Some(1)
        }),
        ("empty log", |agent| agent.conversation.last_seq = 0),
        ("longer log", |agent| agent.conversation.last_seq = 2),
        ("turn", |agent| agent.conversation.active_turn = Some(1)),
        ("timeout", |agent| {
            agent.conversation.turn_timeout = Some(timeout(agent))
        }),
        ("settings", |agent| {
            agent.conversation.settings = Some(settings(None))
        }),
        ("guidance", |agent| {
            agent.conversation.managed_guidance_revision = 1
        }),
        ("operation", |agent| {
            agent.conversation.operation = Some(operation(1, AgentOperationIntent::Interrupt))
        }),
        ("queue", |agent| {
            agent.conversation.queued_messages.push(message(1))
        }),
        ("fence", |agent| agent.work.next_fence = 0),
        ("skills", |agent| agent.work.resolved_skills = Some(vec![])),
        ("title", |agent| {
            agent.conversation.preferences.title = Some("title".into())
        }),
        ("observations", |agent| {
            agent.conversation.observations.metadata.working_directory = Some("/work".into())
        }),
        ("starting twice", |agent| {
            agent.status = AgentStatus::Restarting
        }),
        ("empty digest", |agent| {
            agent.creation_fingerprint = String::new()
        }),
    ];
    for (label, change) in faults {
        let mut agent = new_agent();
        change(&mut agent);
        assert_eq!(
            agent.validate_for_admission(&tree),
            invalid("agent.admission"),
            "{label}"
        );
    }
    let mut longest = new_agent();
    longest.creation_key = "k".repeat(256);
    assert_eq!(longest.validate_for_admission(&tree), Ok(()));
    // A runtime effect that another check covers does not refuse the admission here.
    longest
        .work
        .receipts
        .push(receipt(AgentEffect::AddWorktree, "add"));
    longest.ready_at = Some(NOW.into());
    assert_eq!(longest.validate_for_admission(&tree), Ok(()));

    for (status, assigned) in [
        (WorktreeStatus::Ready, Some("agent")),
        (WorktreeStatus::Creating, None),
        (WorktreeStatus::Creating, Some("other")),
    ] {
        let mut other = worktree(status);
        other.agent_id = assigned.map(|id| AgentId(id.into()));
        assert_eq!(
            new_agent().validate_for_admission(&other),
            invalid("agent.admission")
        );
    }

    // Without a base commit only the lifecycle path without any runtime effect is admitted.
    let mut bare = worktree(WorktreeStatus::Creating);
    bare.base_commit.clear();
    let mut agent = new_agent();
    assert_eq!(
        agent.validate_for_admission(&bare),
        invalid("agent.bootstrap")
    );
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "operation".into(),
    };
    assert_eq!(agent.validate_for_admission(&bare), Ok(()));
    agent
        .work
        .receipts
        .push(receipt(AgentEffect::AddWorktree, "add"));
    agent.revision = 2;
    assert_eq!(
        agent.validate_for_admission(&bare),
        invalid("agent.bootstrap")
    );

    let mut first = new_agent();
    let mut record = FirstMessageRecord::new("creation-1", "hello", NOW).unwrap();
    first.conversation.first_message = Some(record.clone());
    assert_eq!(first.validate_for_admission(&tree), Ok(()));
    record.text = "changed".into();
    first.conversation.first_message = Some(record);
    assert_eq!(
        first.validate_for_admission(&tree),
        invalid("agent.conversation.first_message")
    );
}

#[test]
fn a_stored_timeout_belongs_to_its_agent() {
    let mut agent = ready_agent();
    agent.conversation.turn_timeout = Some(timeout(&agent));
    assert_eq!(agent.validate_conversation(), Ok(()));
    let foreign: [Change<Agent>; 3] = [
        ("agent", |agent| agent.id = AgentId("other".into())),
        ("key", |agent| agent.creation_key = "other".into()),
        ("digest", |agent| {
            agent.creation_fingerprint = "b".repeat(64)
        }),
    ];
    for (label, change) in foreign {
        let mut other = agent.clone();
        change(&mut other);
        // The timeout is refused before a broken conversation.
        other.conversation.conversation_id = None;
        assert_eq!(
            other.validate_conversation(),
            invalid("agent.turn_timeout"),
            "{label}"
        );
    }
    for valid in [false, true] {
        for same_incarnation in [false, true] {
            for open in [false, true] {
                let check = Some(TimeoutCheck {
                    valid,
                    same_incarnation,
                    open,
                });
                assert_eq!(retained_timeout(check).is_ok(), valid && same_incarnation);
                assert_eq!(
                    timeout_blocks_purge(check),
                    !(valid && same_incarnation) || open
                );
            }
        }
    }
    assert_eq!(retained_timeout(None), Ok(()));
}

#[test]
fn only_an_ended_timeout_of_this_agent_allows_the_purge() {
    let mut agent = ready_agent();
    assert!(!agent.blocks_retired_sandbox_purge());
    let open = timeout(&agent);
    agent.conversation.turn_timeout = Some(open.clone());
    assert!(agent.blocks_retired_sandbox_purge());
    for ended in [open.expire(1, 3_000).unwrap(), open.supersede(1).unwrap()] {
        agent.conversation.turn_timeout = Some(ended);
        assert!(!agent.blocks_retired_sandbox_purge());
        let mut other = agent.clone();
        other.creation_key = "other".into();
        assert!(other.blocks_retired_sandbox_purge());
    }
}

#[test]
fn the_queue_rises_and_holds_at_most_64_messages() {
    let queue: Vec<_> = (1..=65).map(message).collect();
    let mut agent = ready_agent();
    for length in [0, 1, 2, 63, 64] {
        agent.conversation.queued_messages = queue[..length].to_vec();
        assert_eq!(agent.validate_conversation(), Ok(()), "{length}");
        assert!(queue_in_order(&queue[..length]));
    }
    let mut refused = vec![queue.clone()];
    for (first, second) in [(2, 2), (3, 2), (u64::MAX, 1)] {
        refused.push(vec![message(first), message(second)]);
        refused.push(vec![message(1), message(first), message(second)]);
    }
    for messages in refused {
        assert!(!queue_in_order(&messages));
        agent.conversation.queued_messages = messages;
        assert_eq!(agent.validate_conversation(), invalid("agent.conversation"));
    }
}

#[test]
fn a_stored_conversation_needs_each_valid_part() {
    let mut kept = ready_agent();
    kept.conversation.operation = Some(operation(9, AgentOperationIntent::Interrupt));
    kept.conversation.settings = Some(settings(Some("own prompt")));
    kept.conversation.queued_messages.push(message(3));
    kept.conversation.first_message =
        Some(FirstMessageRecord::new("creation-1", "hello", NOW).unwrap());
    assert_eq!(kept.validate_conversation(), Ok(()));
    let faults: [Change<Agent>; 10] = [
        ("operation after the log", |agent| {
            agent.conversation.last_seq = 8
        }),
        ("operation", |agent| {
            let operation = agent.conversation.operation.as_mut().unwrap();
            operation.dispatch_fenced_at = "never".into();
        }),
        ("settings", |agent| {
            agent.conversation.settings.as_mut().unwrap().model = " ".into()
        }),
        ("queued message", |agent| {
            agent.conversation.queued_messages[0].payload_sha256 = "d".repeat(64)
        }),
        ("first message", |agent| {
            agent.conversation.first_message.as_mut().unwrap().text = "changed".into()
        }),
        ("conversation", |agent| {
            agent.conversation.conversation_id = None
        }),
        ("generation", |agent| {
            agent.conversation.runtime_generation = None
        }),
        ("generation zero", |agent| {
            agent.conversation.runtime_generation = Some(0)
        }),
        ("turn while ready", |agent| {
            agent.conversation.active_turn = Some(1)
        }),
        ("turn zero", |agent| {
            agent.status = AgentStatus::Working;
            agent.conversation.active_turn = Some(0);
        }),
    ];
    for (label, change) in faults {
        let mut agent = kept.clone();
        change(&mut agent);
        assert_eq!(
            agent.validate_conversation(),
            invalid("agent.conversation"),
            "{label}"
        );
    }
}

#[test]
fn only_a_live_agent_accepts_its_first_stop() {
    use AgentStatus::*;
    for status in [
        Starting,
        Ready,
        Working,
        WaitingApproval,
        Paused,
        Stopping,
        Stopped,
        Restarting,
        Deleting,
        Failed,
        Deleted,
    ] {
        let mut agent = ready_agent();
        agent.status = status;
        let live = matches!(
            status,
            Starting | Ready | Working | WaitingApproval | Paused
        );
        let before = agent.clone();
        let result = agent.request_stop(AgentStopReason::Owner, "later".into());
        if !live {
            assert_eq!(result, invalid("agent.requested_stop_reason"), "{status:?}");
            assert_eq!(agent, before);
            continue;
        }
        assert_eq!(result, Ok(()));
        assert_eq!(agent.status, Stopping);
        assert_eq!(agent.requested_stop_reason, Some(AgentStopReason::Owner));
        assert_eq!(
            (agent.stop_reason.as_ref(), agent.stopped_at.as_ref()),
            (None, None)
        );
        assert_eq!((agent.revision, agent.updated_at.as_str()), (2, "later"));
        let stopping = agent.clone();
        assert_eq!(
            agent.request_stop(AgentStopReason::Operator, "again".into()),
            invalid("agent.requested_stop_reason")
        );
        assert_eq!(agent, stopping);
    }
    let mut recorded = ready_agent();
    recorded.stop_reason = Some(AgentStopReason::Failed);
    assert_eq!(
        recorded.request_stop(AgentStopReason::Owner, "later".into()),
        invalid("agent.requested_stop_reason")
    );
}

#[test]
fn a_stop_fails_only_the_unconfirmed_last_skill() {
    use AgentSkillInstallStatus::{Failed, Installed, Pending};
    let mut agent = ready_agent();
    agent.work.live_skills = vec![skill(Pending), skill(Pending)];
    let live = agent.clone();
    agent.fail_pending_skill_for_stop();
    assert_eq!(agent, live);
    agent
        .request_stop(AgentStopReason::Owner, NOW.into())
        .unwrap();
    assert_eq!(agent.work.live_skills[0], live.work.live_skills[0]);
    assert_eq!(agent.work.live_skills[1].status, Failed);
    assert_eq!(
        agent.work.live_skills[1].error.as_deref(),
        Some("agent_stopped_before_skill_confirmation")
    );
    for status in [Installed, Failed] {
        let mut agent = ready_agent();
        agent.work.live_skills = vec![skill(Pending), skill(status)];
        let skills = agent.work.live_skills.clone();
        agent
            .request_stop(AgentStopReason::Owner, NOW.into())
            .unwrap();
        assert_eq!(agent.work.live_skills, skills);
        assert!(!stop_fails_skill(AgentStatus::Stopping, Some(status)));
    }
    assert!(!stop_fails_skill(AgentStatus::Stopping, None));
    assert!(!stop_fails_skill(AgentStatus::Stopped, Some(Pending)));
}

#[test]
fn an_interruption_ends_the_turn_once() {
    let mut conversation = ready_agent().conversation;
    assert_eq!(conversation.interrupt_active_turn(), None);
    conversation.active_turn = Some(7);
    assert_eq!(
        conversation.interrupt_active_turn(),
        Some(AgentLogKind::TurnInterrupted { turn_sequence: 7 })
    );
    assert_eq!(conversation.active_turn, None);
    assert_eq!(conversation.interrupt_active_turn(), None);
    assert_eq!(interrupted_turn(Some(0)).ended, Some(0));

    // A write that still holds dispatch is forgotten, a settled one stays.
    conversation.operation = Some(operation(4, AgentOperationIntent::Interrupt));
    let mut settled = conversation.clone();
    conversation.drop_unresolved_operation();
    assert_eq!(conversation.operation, None);
    let record = settled.operation.as_mut().unwrap();
    record.mark_write_confirmed(NOW.into()).unwrap();
    let kept = settled.clone();
    settled.drop_unresolved_operation();
    assert_eq!(settled, kept);
}

#[test]
fn an_interrupted_first_message_fails_only_after_its_dispatch() {
    let mut conversation = ready_agent().conversation;
    assert_eq!(conversation.fail_interrupted_first_message(NOW), Ok(None));
    let mut first = FirstMessageRecord::new("creation-1", "hello", NOW).unwrap();
    conversation.first_message = Some(first.clone());
    let queued = conversation.clone();
    assert_eq!(conversation.fail_interrupted_first_message(NOW), Ok(None));
    assert_eq!(conversation, queued);
    first.fence_dispatch_for(2, 3, 4, NOW.into()).unwrap();
    conversation.first_message = Some(first);
    assert_eq!(
        conversation.fail_interrupted_first_message(NOW),
        Ok(Some(AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        }))
    );
    let failed = conversation.clone();
    assert_eq!(conversation.fail_interrupted_first_message(NOW), Ok(None));
    assert_eq!(conversation, failed);
}

#[test]
fn a_close_names_the_one_open_process() {
    let other = [
        AgentEffect::AddWorktree,
        AgentEffect::MaterializeHome,
        AgentEffect::CloseProcess,
        AgentEffect::RemoveHome,
        AgentEffect::RemoveWorktree,
    ];
    let debt = |id: &str| AgentCleanupDebt::open(id.into(), "a".repeat(64));
    let refused = || SandboxModelError::InvalidValue {
        field: "agent.work.open_process",
    };
    let mut agent = ready_agent();
    agent.work.receipts = other
        .map(|effect| receipt(effect, "agent:agent:open:v1"))
        .into();
    assert_eq!(agent.close_process_request().unwrap_err(), refused());
    for (open, close) in [
        ("agent:agent:open:v1", "agent:agent:close:v1"),
        ("agent:agent:open:2:v1", "agent:agent:close:2:v1"),
    ] {
        let mut completed = agent.clone();
        completed
            .work
            .receipts
            .push(receipt(AgentEffect::OpenConversation, open));
        let mut uncertain = agent.clone();
        uncertain.work.cleanup_debt.push(debt(open));
        for one in [&completed, &uncertain] {
            let request = one.close_process_request().unwrap();
            assert_eq!(
                serde_json::to_value(request).unwrap()["operation_id"],
                close
            );
        }
        // A second open operation is refused, wherever it is recorded.
        let mut both = completed.clone();
        both.work.cleanup_debt.push(debt("agent:agent:open:3:v1"));
        completed.work.receipts.push(receipt(
            AgentEffect::OpenConversation,
            "agent:agent:open:3:v1",
        ));
        uncertain
            .work
            .cleanup_debt
            .push(debt("agent:agent:open:3:v1"));
        for two in [&both, &completed, &uncertain] {
            assert_eq!(two.close_process_request().unwrap_err(), refused());
        }
    }
    let mut foreign = agent.clone();
    foreign.work.cleanup_debt.push(debt("agent:other:open:v1"));
    assert_eq!(foreign.close_process_request().unwrap_err(), refused());
    assert_eq!(
        open_process_operation(&foreign.work.receipts, &foreign.work.cleanup_debt),
        Ok("agent:other:open:v1")
    );
}

#[test]
fn a_counter_is_stored_once_it_counts() {
    let mut agent = new_agent();
    let field = "managed_guidance_revision";
    let stored = serde_json::to_value(&agent).unwrap();
    assert!(stored["conversation"].get(field).is_none());
    agent.conversation.managed_guidance_revision = 1;
    let stored = serde_json::to_value(&agent).unwrap();
    assert_eq!(stored["conversation"][field], 1);
    assert_eq!(serde_json::from_value::<Agent>(stored).unwrap(), agent);
    assert!(counter_unset(&0) && !counter_unset(&u64::MAX));
}

#[test]
fn saved_settings_replace_the_profile_as_a_whole() {
    let mut agent = new_agent();
    let from_profile = AgentSettings {
        model: "model-a".into(),
        reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    };
    assert_eq!(agent.settings(), from_profile);
    agent.profile.content.model = None;
    assert_eq!(agent.settings().model, "");
    for prompt in [None, Some(""), Some("own prompt")] {
        agent.conversation.settings = Some(settings(prompt));
        assert_eq!(agent.settings(), settings(prompt));
    }
}

#[test]
fn an_empty_model_name_is_no_choice() {
    let mut agent = new_agent();
    assert_eq!(agent.selected_model().as_deref(), Some("model-a"));
    for unnamed in [None, Some(String::new())] {
        agent.profile.content.model = unnamed;
        assert_eq!(agent.selected_model(), None);
    }
    agent.conversation.settings = Some(settings(None));
    assert_eq!(agent.selected_model().as_deref(), Some("model-b"));
    agent.conversation.settings.as_mut().unwrap().model.clear();
    assert_eq!(agent.selected_model(), None);
    assert_eq!(named_model(" "), Some(" "));
}

#[test]
fn a_saved_prompt_replaces_the_profile_prompt() {
    let mut agent = new_agent();
    assert_eq!(agent.system_prompt(), "Be exact.");
    agent.conversation.settings = Some(settings(None));
    assert_eq!(agent.system_prompt(), "Be exact.");
    for prompt in ["", "own prompt"] {
        agent.conversation.settings = Some(settings(Some(prompt)));
        assert_eq!(agent.system_prompt(), prompt);
        assert_eq!(effective_prompt(Some(prompt), "profile"), prompt);
    }
}

#[test]
fn only_its_own_unconfirmed_operation_is_replayed() {
    let mut agent = ready_agent();
    assert!(!agent.settings_pending() && agent.managed_context_for_replay().is_none());
    let context = AgentOperationIntent::RefreshContext {
        service_origin: None,
        revision: 1,
        readiness_receipt: "a".repeat(64),
        guidance: "guidance".into(),
        previous_guidance: vec![],
        settings: settings(None),
        working_directory: None,
    };
    for (intent, pending, replayed) in [
        (update_settings(), true, false),
        (context, false, true),
        (AgentOperationIntent::Interrupt, false, false),
    ] {
        let mut record = operation(4, intent);
        agent.conversation.operation = Some(record.clone());
        assert_eq!(agent.settings_pending(), pending);
        assert_eq!(
            agent.managed_context_for_replay(),
            replayed.then_some(&record)
        );
        record.mark_write_confirmed(NOW.into()).unwrap();
        agent.conversation.operation = Some(record);
        assert!(!agent.settings_pending() && agent.managed_context_for_replay().is_none());
    }
    use AgentOperationDelivery::*;
    for state in [
        DispatchFenced,
        WriteConfirmed,
        ExecutionObserved,
        PreWriteFailed,
        RecoveryRequired,
        RuntimeLost,
    ] {
        let waits = matches!(state, DispatchFenced | RecoveryRequired);
        for kind in [
            AgentOperationKind::SendMessage,
            AgentOperationKind::Steer,
            AgentOperationKind::Interrupt,
            AgentOperationKind::AnswerApproval,
            AgentOperationKind::UpdateSettings,
            AgentOperationKind::RefreshContext,
        ] {
            assert_eq!(
                settings_await_replay(kind, state),
                waits && kind == AgentOperationKind::UpdateSettings
            );
            assert_eq!(
                context_awaits_replay(kind, state),
                waits && kind == AgentOperationKind::RefreshContext
            );
        }
    }
}
