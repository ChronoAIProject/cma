use super::AgentOutputCapture;
use crate::profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort};
use crate::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOrigin, AgentStatus, AgentStopReason, AgentWorkState,
    ConversationState, RecordedToolOutput, TypedFailure,
};
use crate::{
    AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId, SubjectId,
    WorkspaceId, WorktreeId,
};

const T0: &str = "2026-11-28T00:00:00Z";
const T1: &str = "2026-11-28T00:00:01Z";
const T2: &str = "2026-11-28T00:00:02Z";

fn working_agent() -> Agent {
    Agent {
        id: AgentId("agt_capture".into()),
        worktree_id: WorktreeId("wkt_capture".into()),
        workspace_id: WorkspaceId("wks_capture".into()),
        sandbox_id: SandboxId("sbx_capture".into()),
        owner: SubjectId::new("owner-a"),
        creation_key: "manual:agt_capture".into(),
        creation_fingerprint: "d".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("profile-capture".into()),
            revision: 1,
            digest: "e".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Usage,
        ]),
        status: AgentStatus::Working,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conv-1".into()),
            runtime_generation: Some(1),
            last_seq: 4,
            first_message: None,
            active_turn: Some(3),
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(T0.into()),
        failure: None,
        title: None,
        created_at: T0.into(),
        updated_at: T0.into(),
        ready_at: Some(T0.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 5,
    }
}

fn entry(agent: &Agent, seq: u64, at: &str, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: at.into(),
        kind,
    }
}

#[test]
fn proves_multi_revision_streaming_tool_and_terminal_advances() {
    let before = working_agent();

    // Two text deltas plus turn completion across multiple revisions and timestamps.
    let rows = vec![
        entry(
            &before,
            5,
            T1,
            AgentLogKind::AgentMessageDelta {
                offset: 0,
                content: "hello ".into(),
            },
        ),
        entry(
            &before,
            6,
            T2,
            AgentLogKind::AgentMessageDelta {
                offset: 6,
                content: "world".into(),
            },
        ),
        entry(
            &before,
            7,
            T2,
            AgentLogKind::AgentMessage {
                content: "hello world".into(),
            },
        ),
        entry(
            &before,
            8,
            T2,
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ),
        entry(
            &before,
            9,
            T2,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ),
    ];
    let mut after = before.clone();
    after.revision += 3;
    after.updated_at = T2.into();
    after.status = AgentStatus::Ready;
    after.conversation.active_turn = None;
    after.conversation.last_seq = 9;
    assert!(before.may_have_output_advance(&after, Some(3)));
    assert!(before.proves_output_advance(&after, 3, &rows));

    // Tool call + approval wait + resolution + tool output + turn failure across revisions.
    let tool_rows = vec![
        entry(
            &before,
            5,
            T1,
            AgentLogKind::ToolCallStarted {
                call_id: "call-1".into(),
                title: "run".into(),
                kind: "command".into(),
                status: "running".into(),
            },
        ),
        entry(
            &before,
            6,
            T1,
            AgentLogKind::ApprovalRequested {
                approval_id: "apr-1".into(),
                action: Some("run".into()),
                detail: None,
                runtime_locator: None,
            },
        ),
        entry(
            &before,
            7,
            T1,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::WaitingApproval,
            },
        ),
        entry(
            &before,
            8,
            T2,
            AgentLogKind::ApprovalResolved {
                approval_id: "apr-1".into(),
                decision: "allow".into(),
            },
        ),
        entry(
            &before,
            9,
            T2,
            AgentLogKind::StatusChanged {
                from: AgentStatus::WaitingApproval,
                to: AgentStatus::Working,
            },
        ),
        entry(
            &before,
            10,
            T2,
            AgentLogKind::ToolOutputReported {
                call_id: "call-1".into(),
                output: RecordedToolOutput {
                    text: "stderr".into(),
                    truncated: false,
                },
            },
        ),
        entry(
            &before,
            11,
            T2,
            AgentLogKind::TurnFailed {
                turn_sequence: 3,
                failure: TypedFailure {
                    class: "agent_turn_failed".into(),
                    detail: "boom".into(),
                },
            },
        ),
        entry(
            &before,
            12,
            T2,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ),
    ];
    let mut after_tool = before.clone();
    after_tool.revision += 5;
    after_tool.updated_at = T2.into();
    after_tool.status = AgentStatus::Ready;
    after_tool.conversation.active_turn = None;
    after_tool.conversation.last_seq = 12;
    assert!(before.may_have_output_advance(&after_tool, Some(3)));
    assert!(before.proves_output_advance(&after_tool, 3, &tool_rows));
}

#[test]
fn proves_post_turn_next_turn_and_stopped_advances() {
    let mut completed = working_agent();
    completed.status = AgentStatus::Ready;
    completed.conversation.active_turn = None;
    completed.conversation.last_seq = 8;

    // Post-turn UsageUpdated + next turn starting while observing completed turn 3.
    let rows = vec![
        entry(
            &completed,
            9,
            T1,
            AgentLogKind::UsageUpdated {
                input_tokens: 10,
                output_tokens: 20,
                context_used: 30,
                context_window: Some(100),
                turn_sequence: Some(3),
                turn_input_tokens: 10,
                turn_output_tokens: 20,
            },
        ),
        entry(
            &completed,
            10,
            T2,
            AgentLogKind::TurnStarted {
                turn_sequence: 10,
                model: Some("model-a".into()),
                origin_key: None,
            },
        ),
        entry(
            &completed,
            11,
            T2,
            AgentLogKind::OwnerMessage {
                content: "next".into(),
            },
        ),
        entry(
            &completed,
            12,
            T2,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Working,
            },
        ),
    ];
    let mut after = completed.clone();
    after.revision += 2;
    after.updated_at = T2.into();
    after.status = AgentStatus::Working;
    after.conversation.active_turn = Some(10);
    after.conversation.last_seq = 12;
    assert!(completed.may_have_output_advance(&after, Some(3)));
    assert!(completed.proves_output_advance(&after, 3, &rows));

    // Historical turn 3 observation while later turn 10 advances.
    let later_delta = vec![entry(
        &after,
        13,
        T2,
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: "later".into(),
        },
    )];
    let mut after_later = after.clone();
    after_later.revision += 1;
    after_later.conversation.last_seq = 13;
    assert!(after.may_have_output_advance(&after_later, Some(3)));
    assert!(after.proves_output_advance(&after_later, 3, &later_delta));

    // Owner stop interrupting an active turn (both with and without StatusChanged).
    let before = working_agent();
    for with_status in [false, true] {
        let mut stop_rows = vec![
            entry(
                &before,
                5,
                T1,
                AgentLogKind::TurnInterrupted { turn_sequence: 3 },
            ),
            entry(
                &before,
                6,
                T1,
                AgentLogKind::Stopped {
                    reason: "owner".into(),
                },
            ),
        ];
        if with_status {
            stop_rows.push(entry(
                &before,
                7,
                T1,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::Stopped,
                },
            ));
        }
        let mut stopped = before.clone();
        stopped.revision += 1;
        stopped.updated_at = T1.into();
        stopped.status = AgentStatus::Stopped;
        stopped.stopped_at = Some(T1.into());
        stopped.stop_reason = Some(AgentStopReason::Owner);
        stopped.conversation.active_turn = None;
        stopped.conversation.last_seq = before.conversation.last_seq + stop_rows.len() as u64;
        assert!(before.proves_output_advance(&stopped, 3, &stop_rows));
    }
}

#[test]
fn accepts_monotonic_non_log_revisions_and_refuses_drift_or_corruption() {
    let before = working_agent();
    assert!(before.has_same_output_head(&before));

    let mut titled = before.clone();
    titled.revision += 2;
    titled.title = Some("Generated title".into());
    titled.requested_stop_reason = Some(AgentStopReason::Owner);
    titled.updated_at = T1.into();
    assert!(before.has_same_output_head(&titled));
    assert!(before.proves_output_advance(&titled, 3, &[]));
    assert!(!before.may_have_output_advance(&titled, Some(3)));

    // Same-revision drift and revision regression must fail closed.
    let mut same_rev = before.clone();
    same_rev.title = Some("Different captured title".into());
    assert!(!before.has_same_output_head(&same_rev));
    assert!(!before.proves_output_advance(&same_rev, 3, &[]));

    let mut regressed = before.clone();
    regressed.revision -= 1;
    assert!(!before.has_same_output_head(&regressed));

    // Legitimate delta row used to verify negative identity/sequence/state checks.
    let delta = vec![entry(
        &before,
        5,
        T1,
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: "ok".into(),
        },
    )];
    let mut after = before.clone();
    after.revision += 1;
    after.updated_at = T1.into();
    after.conversation.last_seq = 5;
    assert!(before.proves_output_advance(&after, 3, &delta));

    for mutate in [
        (|a: &mut Agent| a.owner = SubjectId::new("owner-b")) as fn(&mut Agent),
        |a| a.creation_key.push_str("-replaced"),
        |a| a.created_at = T2.into(),
        |a| a.deleted_at = Some(T1.into()),
        |a| a.conversation.runtime_generation = Some(2),
        |a| a.conversation.conversation_id = Some("conv-2".into()),
        |a| a.conversation.active_turn = Some(99),
        |a| a.conversation.active_turn = None,
        |a| a.status = AgentStatus::Ready,
        |a| a.revision = 5,
        |a| a.revision = 5 + 65,
        |a| a.conversation.last_seq = 4,
    ] {
        let mut bad = after.clone();
        mutate(&mut bad);
        assert!(!before.proves_output_advance(&bad, 3, &delta));
    }
    assert!(!before.proves_output_advance(&after, 4, &delta));
    assert!(!before.proves_output_advance(&after, 0, &delta));
    assert!(!before.proves_output_advance(&after, 3, &[]));

    // Forbidden lifecycle / generation rows fail closed.
    for forbidden in [
        AgentLogKind::Created {
            workspace_id: before.workspace_id.clone(),
            worktree_id: before.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conv-1".into(),
            runtime_generation: 1,
        },
        AgentLogKind::RuntimeGenerationRetired {
            previous_generation: 1,
            runtime_generation: 2,
        },
        AgentLogKind::Deleted,
        AgentLogKind::TurnStarted {
            turn_sequence: 5,
            model: None,
            origin_key: None,
        },
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: String::new(),
        },
    ] {
        let rows = vec![entry(&before, 5, T1, forbidden)];
        assert!(!before.proves_output_advance(&after, 3, &rows));
    }
}

#[test]
fn a_full_output_batch_requires_every_row_across_point_pages() {
    use crate::sandbox::store::{indexed::OUTPUT_PAGE_POINTS, MAX_AGENT_LOG_BATCH_SIZE};

    let before = working_agent();
    let mut rows: Vec<_> = (1..=MAX_AGENT_LOG_BATCH_SIZE as u64 + 1)
        .map(|i| {
            entry(
                &before,
                before.conversation.last_seq + i,
                T1,
                AgentLogKind::AgentMessageDelta {
                    offset: (i - 1) as u32,
                    content: "x".into(),
                },
            )
        })
        .collect();
    let mut after = before.clone();
    after.revision += 1;
    for count in [
        OUTPUT_PAGE_POINTS,
        OUTPUT_PAGE_POINTS + 1,
        MAX_AGENT_LOG_BATCH_SIZE,
    ] {
        after.conversation.last_seq = before.conversation.last_seq + count as u64;
        assert!(before.may_have_output_advance(&after, Some(3)));
        assert!(before.proves_output_advance(&after, 3, &rows[..count]));
        assert!(!before.proves_output_advance(&after, 3, &rows[..count - 1]));
        assert!(!after.may_have_output_advance(&before, Some(3)));
    }
    after.conversation.last_seq += 1;
    assert!(!before.may_have_output_advance(&after, Some(3)));
    assert!(!before.proves_output_advance(&after, 3, &rows));

    after.conversation.last_seq -= 1;
    rows.pop();
    rows[OUTPUT_PAGE_POINTS].seq -= 1;
    assert!(!before.proves_output_advance(&after, 3, &rows));
}
