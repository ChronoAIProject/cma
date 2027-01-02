use cma_operation_runner::agent_model_validation::*;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};

#[test]
fn worktree_lineage_requires_every_coordinate() {
    let agent = AgentWorktreeLineage {
        worktree: "tree",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
    };
    assert!(agent_worktree_lineage(agent, agent));
    for worktree in [
        AgentWorktreeLineage {
            worktree: "other",
            ..agent
        },
        AgentWorktreeLineage {
            workspace: "other",
            ..agent
        },
        AgentWorktreeLineage {
            sandbox: "other",
            ..agent
        },
        AgentWorktreeLineage {
            owner: "other",
            ..agent
        },
    ] {
        assert!(!agent_worktree_lineage(agent, worktree));
    }
}

#[test]
fn prerequisites_keep_ready_assignment_revision_order() {
    use AgentPrerequisite::*;

    for (status, assignee, revision, fence, expected) in [
        (WorktreeStatus::Creating, None, 0, 0, WorktreeNotReady),
        (WorktreeStatus::Ready, None, 0, 0, WorktreeNotAssigned),
        (
            WorktreeStatus::Ready,
            Some("other"),
            0,
            0,
            WorktreeNotAssigned,
        ),
        (WorktreeStatus::Ready, Some("agent"), 0, 1, Revision),
        (WorktreeStatus::Ready, Some("agent"), 1, 0, Revision),
        (WorktreeStatus::Ready, Some("agent"), 1, 1, ReadConversation),
    ] {
        assert_eq!(
            agent_prerequisite(status, assignee, "agent", revision, fence),
            expected
        );
    }
}

#[test]
fn conversation_identity_covers_legacy_and_byte_bounds() {
    use AgentStatus::*;

    for status in [Ready, Working, WaitingApproval, Paused] {
        assert!(!agent_conversation_identity(status, None, None, None));
    }
    for status in [Stopped, Deleted] {
        assert!(agent_conversation_identity(status, None, None, None));
        assert!(!agent_conversation_identity(
            status,
            Some("old"),
            None,
            None
        ));
    }
    assert!(!agent_conversation_identity(
        Starting,
        None,
        Some("chat"),
        None
    ));
    assert!(!agent_conversation_identity(Starting, None, None, Some(1)));
    assert!(!agent_conversation_identity(
        Starting,
        None,
        Some("\u{2003}"),
        Some(1)
    ));
    assert!(!agent_conversation_identity(
        Starting,
        None,
        Some(" chat "),
        Some(0)
    ));
    assert!(agent_conversation_identity(
        Starting,
        None,
        Some(" chat "),
        Some(1)
    ));
    let full = "é".repeat(256);
    assert!(agent_conversation_identity(
        Ready,
        None,
        Some(&full),
        Some(1)
    ));
    assert!(!agent_conversation_identity(
        Ready,
        None,
        Some(&(full + "a")),
        Some(1)
    ));
}

#[test]
fn validation_queue_stops_before_the_unreached_tail() {
    assert!(agent_validation_queue::<u64, _>(&[], 0, |_| panic!(
        "empty queue must not read"
    )));
    assert!(!agent_validation_queue(&[1], 0, |_| panic!(
        "over-capacity must not read"
    )));
    assert!(agent_validation_queue(&[1, 2], 2, |sequence| Some(
        *sequence
    )));
    assert!(!agent_validation_queue(&[1, 1, 5], 3, |sequence| {
        assert_ne!(*sequence, 5);
        Some(*sequence)
    }));
    assert!(!agent_validation_queue(&[1, 2, 5], 3, |sequence| {
        assert_ne!(*sequence, 5);
        (*sequence != 2).then_some(*sequence)
    }));
}

#[test]
fn active_turn_uses_status_and_positive_sequence() {
    assert!(agent_active_turn(AgentStatus::Ready, None));
    assert!(!agent_active_turn(AgentStatus::Ready, Some(1)));
    assert!(!agent_active_turn(AgentStatus::Working, Some(0)));
    assert!(agent_active_turn(AgentStatus::Working, Some(1)));
}

#[test]
fn operation_position_keeps_the_log_boundary() {
    assert!(agent_operation_position(1, 2));
    assert!(agent_operation_position(2, 2));
    assert!(!agent_operation_position(3, 2));
}

#[test]
fn bootstrap_reads_effects_only_for_missing_base() {
    assert!(agent_bootstrap_allows("base", || panic!("base exists")));
    assert!(agent_bootstrap_allows("", || true));
    assert!(!agent_bootstrap_allows("", || false));
}

fn admission_header(fingerprint: &str) -> AgentAdmissionHeader<'_> {
    AgentAdmissionHeader {
        status: AgentStatus::Starting,
        id: "agent",
        revision: 1,
        key: "created",
        fingerprint,
        conversation_supported: true,
        failure_present: false,
        conversation: None,
        generation: None,
        last_seq: 1,
        active_turn: None,
        timeout_present: false,
        settings_present: false,
    }
}

#[test]
fn admission_header_requires_actual_starting_fields() {
    let fingerprint = "a".repeat(64);
    let header = admission_header(&fingerprint);
    let creating = WorktreeStatus::Creating;
    assert!(agent_admission_header(creating, Some("agent"), header));
    assert!(!agent_admission_header(
        WorktreeStatus::Ready,
        Some("agent"),
        header
    ));
    assert!(!agent_admission_header(creating, None, header));
    assert!(!agent_admission_header(creating, Some("other"), header));
    for changed in [
        AgentAdmissionHeader {
            status: AgentStatus::Ready,
            ..header
        },
        AgentAdmissionHeader {
            revision: 2,
            ..header
        },
        AgentAdmissionHeader {
            key: "\u{2003}",
            ..header
        },
        AgentAdmissionHeader {
            fingerprint: &"A".repeat(64),
            ..header
        },
        AgentAdmissionHeader {
            conversation_supported: false,
            ..header
        },
        AgentAdmissionHeader {
            failure_present: true,
            ..header
        },
        AgentAdmissionHeader {
            conversation: Some("chat"),
            ..header
        },
        AgentAdmissionHeader {
            generation: Some(1),
            ..header
        },
        AgentAdmissionHeader {
            last_seq: 2,
            ..header
        },
        AgentAdmissionHeader {
            active_turn: Some(1),
            ..header
        },
        AgentAdmissionHeader {
            timeout_present: true,
            ..header
        },
        AgentAdmissionHeader {
            settings_present: true,
            ..header
        },
    ] {
        assert!(!agent_admission_header(creating, Some("agent"), changed));
    }
}

#[test]
fn admission_tail_requires_unused_work_and_conversation() {
    let tail = AgentAdmissionTail {
        guidance_revision: 0,
        observations_empty: true,
        operation_present: false,
        queue_len: 0,
        next_fence: 1,
        skills_resolved: false,
        recovery_len: 0,
    };
    assert!(agent_admission_tail(tail));
    for changed in [
        AgentAdmissionTail {
            guidance_revision: 1,
            ..tail
        },
        AgentAdmissionTail {
            observations_empty: false,
            ..tail
        },
        AgentAdmissionTail {
            operation_present: true,
            ..tail
        },
        AgentAdmissionTail {
            queue_len: 1,
            ..tail
        },
        AgentAdmissionTail {
            next_fence: 0,
            ..tail
        },
        AgentAdmissionTail {
            skills_resolved: true,
            ..tail
        },
        AgentAdmissionTail {
            recovery_len: 1,
            ..tail
        },
    ] {
        assert!(!agent_admission_tail(changed));
    }
}

#[test]
fn conversation_checks_read_only_the_reached_slots() {
    use AgentConversationRead::*;

    let shape = AgentConversationShape {
        status: AgentStatus::Working,
        identity_valid: true,
        turn: Some(1),
        queue_valid: true,
    };
    for (shape, refuse_at, expected_reads) in [
        (shape, Some(Settings), vec![Settings]),
        (shape, Some(Preferences), vec![Settings, Preferences]),
        (
            AgentConversationShape {
                queue_valid: false,
                ..shape
            },
            None,
            vec![Settings, Preferences],
        ),
        (
            shape,
            Some(FirstMessage),
            vec![Settings, Preferences, FirstMessage],
        ),
        (
            shape,
            Some(Operation),
            vec![Settings, Preferences, FirstMessage, Operation],
        ),
        (
            shape,
            None,
            vec![Settings, Preferences, FirstMessage, Operation],
        ),
    ] {
        let reads = std::cell::RefCell::new(Vec::new());
        let accepted = agent_conversation_checks(shape, |slot| {
            reads.borrow_mut().push(slot);
            Some(slot) != refuse_at
        });
        assert_eq!(accepted, refuse_at.is_none() && shape.queue_valid);
        assert_eq!(reads.into_inner(), expected_reads);
    }
}
